//! Port of rageconv/convert/pipeline.py: end-to-end GTA V -> GTA VI vehicle conversion and the `convert` CLI.
use super::bodies::{Body, BodySources};
use crate::gta6::{from_v::{own_rig, NativeLivery, PrepareOptions}, synth::Synthesis, writer::Built};
use crate::ir::{ConversionReport, Fragment};
use crate::lod::LodMap;
use crate::skeleton::shared::SharedRig;
use crate::validate::{registry::Registry, structural::{self, ValidationReport}};
use crate::value::{Dict, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

pub const LEVEL_SUFFIXES: [&str; 3] = ["_hi", "_mid", "_lo"];
pub const LEVEL_ORDER: [&str; 3] = ["_hi", "_mid", ""];
const LOD_LABEL: [&str; 4] = ["high", "med", "low", "vlow"];
pub const MID_FROM_HI: &str = "temporary: _mid built from converted _hi geometry";

pub(super) fn blend_middle(high: &LevelSpec, mid: &LevelSpec, options: &ConvertOptions) -> bool {
    let test_near = option_env!("RAGECONV_TEST_NEAR_HI") == Some("1");
    mid.level == "_mid" && options.plate.is_none() && high.source != mid.source
        && level_suffix(&mid.source).is_empty()
        && matches!(mid.lods.as_slice(), [a, b] if a == b || test_near)
}

/// Body level of a source file from its base name: 'x_hi.yft' -> '_hi', 'x.yft' -> ''.
pub fn level_suffix(path: &str) -> String {
    let base = Path::new(path)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let stem = match base.rfind('.') {
        Some(i) if i > 0 => base[..i].to_string(),
        _ => base,
    }
    .to_lowercase();
    for s in LEVEL_SUFFIXES {
        if stem.ends_with(s) {
            return s.to_string();
        }
    }
    String::new()
}

/// Registration name of a vehicle-specific texture of add-on model `model`: '<model>/<texture>', lower case.
pub fn texture_key_name(model: &str, texture: &str) -> String {
    format!("{model}/{texture}").to_lowercase()
}

/// GTA VI lod_dist per detail level.
pub fn vi_level_distances(level: &str) -> Vec<f64> {
    match level {
        "_hi" => vec![15.0],
        "_mid" => vec![30.0, 9998.0],
        _ => vec![9998.0],
    }
}

#[derive(Clone, Debug)]
pub struct LevelSpec {
    pub level: String,
    pub source: String,
    pub lods: Vec<usize>,
    pub distances: Vec<f64>,
    pub approximation: Option<String>,
    pub notes: Vec<String>,
}

impl LevelSpec {
    fn new(
        level: &str,
        source: &str,
        lods: Vec<usize>,
        distances: Vec<f64>,
        approximation: Option<&str>,
    ) -> Self {
        LevelSpec {
            level: level.into(),
            source: source.into(),
            lods,
            distances,
            approximation: approximation.map(String::from),
            notes: vec![],
        }
    }

    /// `as_dict()` (also the golden form of the dataclass fields via `to_value`).
    pub fn as_json(&self) -> serde_json::Value {
        serde_json::json!({
            "level": self.level,
            "source": basename(&self.source),
            "gta5_lods": self.lods.iter().map(|&k| format!("{} (LOD {k})", LOD_LABEL[k])).collect::<Vec<_>>(),
            "vi_lod_dist": self.distances,
            "approximation": self.approximation,
            "notes": self.notes,
        })
    }

    /// `as_dict()`
    pub fn as_dict(&self) -> Value {
        let mut d = Dict::new();
        d.set("level", self.level.as_str());
        d.set("source", basename(&self.source));
        d.set("gta5_lods", Value::List(self.lods.iter().map(|&k| Value::Str(format!("{} (LOD {k})", LOD_LABEL[k]))).collect()));
        d.set("vi_lod_dist", Value::List(self.distances.iter().map(|&x| Value::Float(x)).collect()));
        d.set("approximation", self.approximation.clone());
        d.set("notes", Value::List(self.notes.iter().map(|s| Value::Str(s.clone())).collect()));
        Value::Dict(d)
    }

    pub fn to_value(&self) -> Value {
        let mut d = crate::value::Dict::new();
        d.set("level", self.level.as_str());
        d.set("source", self.source.as_str());
        d.set(
            "lods",
            Value::List(self.lods.iter().map(|&k| Value::Int(k as i128)).collect()),
        );
        d.set(
            "distances",
            Value::List(self.distances.iter().map(|&x| Value::Float(x)).collect()),
        );
        d.set("approximation", self.approximation.clone());
        d.set(
            "notes",
            Value::List(self.notes.iter().map(|s| Value::Str(s.clone())).collect()),
        );
        Value::Obj(Box::new(crate::value::Obj {
            class: "LevelSpec".into(),
            fields: d,
        }))
    }
}

pub fn basename(p: &str) -> String {
    Path::new(p)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| p.to_string())
}

/// Assign the LODs of the GTA V body files to the three GTA VI detail-level resources.
/// `present_lods(path)` returns the populated LOD slots of a body file (`_present_lods`).
pub fn plan_levels(
    sources: &[String],
    keep_unmapped_lods: bool,
    present_lods: &mut dyn FnMut(&str) -> Result<Vec<usize>, String>,
) -> Result<Vec<LevelSpec>, String> {
    let mut by: Vec<(String, String)> = vec![];
    for s in sources {
        let lv = level_suffix(s);
        if let Some((_, prev)) = by.iter().find(|(l, _)| *l == lv) {
            let label = if lv.is_empty() {
                "(base)".to_string()
            } else {
                lv.clone()
            };
            return Err(format!(
                "two sources for body level {label}: {prev} and {s}"
            ));
        }
        if !LEVEL_ORDER.contains(&lv.as_str()) {
            return Err(format!("{s}: unsupported body level {lv}"));
        }
        by.push((lv, s.clone()));
    }
    if by.is_empty() {
        return Err("no GTA V body sources".into());
    }
    let mut pres: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (lv, p) in &by {
        pres.insert(lv.clone(), present_lods(p)?);
    }
    // An empty optional resource must not hide a usable file at another level.
    by.retain(|(lv, _)| !pres[lv].is_empty());
    if by.is_empty() {
        return Err("No vehicle body geometry in any source LOD".into());
    }
    let get = |lv: &str| by.iter().find(|(l, _)| l == lv).map(|(_, s)| s.clone());
    let (hi, mid, base) = (get("_hi"), get("_mid"), get(""));
    let d_hi = vi_level_distances("_hi");
    let d_mid = vi_level_distances("_mid");
    let d_base = vi_level_distances("");
    let first = |v: &Vec<usize>, n: usize| v[..n.min(v.len())].to_vec();
    let last = |v: &Vec<usize>| v[v.len().saturating_sub(1)..].to_vec();
    let mut out = vec![];
    // _hi
    let sp = if let Some(h) = &hi {
        let p = &pres["_hi"];
        let mut sp = LevelSpec::new("_hi", h, first(p, 1), d_hi.clone(), None);
        if p.len() > 1 {
            sp.notes.push(format!(
                "GTA V _hi LOD(s) {} not used",
                p[1..]
                    .iter()
                    .map(|&k| LOD_LABEL[k])
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        sp
    } else if let Some(b) = &base {
        LevelSpec::new(
            "_hi",
            b,
            first(&pres[""], 1),
            d_hi.clone(),
            Some("_hi built from the GTA V base file high LOD (no GTA V _hi file supplied)"),
        )
    } else {
        LevelSpec::new(
            "_hi",
            mid.as_ref().unwrap(),
            first(&pres["_mid"], 1),
            d_hi.clone(),
            Some("_hi built from the GTA V _mid file high LOD (no _hi or base file)"),
        )
    };
    out.push(sp);
    // _mid
    if let Some(m) = &mid {
        let l = first(&pres["_mid"], 2);
        let n = l.len();
        out.push(LevelSpec::new("_mid", m, l, d_mid[..n].to_vec(), None));
    } else if let Some(b) = &base {
        let bl = &pres[""];
        let lods = if bl.len() >= 3 {
            first(bl, 2)
        } else {
            first(bl, 1)
        };
        let mut sp = LevelSpec::new("_mid", b, lods.clone(), d_mid[..lods.len()].to_vec(), None);
        let unmapped: Vec<usize> = if bl.len() >= 3 {
            bl[lods.len()..bl.len() - 1].to_vec()
        } else {
            vec![]
        };
        if !unmapped.is_empty() && keep_unmapped_lods {
            sp.lods = lods.iter().chain(&unmapped).copied().collect();
            let mut d = vec![d_mid[0], 60.0];
            d.extend(std::iter::repeat(9998.0).take(unmapped.len()));
            sp.distances = d;
            sp.notes.push(format!(
                "GTA V LOD(s) {} placed in _mid slot(s) {}.. (native GTA VI _mid uses two slots; runtime effect unknown)",
                unmapped.iter().map(|&k| LOD_LABEL[k]).collect::<Vec<_>>().join(", "),
                lods.len()
            ));
        } else if !unmapped.is_empty() {
            sp.notes.push(format!(
                "GTA V LOD(s) {} unmapped: no slot in the native GTA VI level layout (keep_unmapped_lods places them in _mid)",
                unmapped.iter().map(|&k| format!("{} (LOD {k})", LOD_LABEL[k])).collect::<Vec<_>>().join(", ")
            ));
        }
        if bl.len() == 1 {
            sp.notes
                .push("GTA V base file has one LOD: _mid and base both use it".into());
        }
        out.push(sp);
    } else {
        out.push(LevelSpec::new(
            "_mid",
            hi.as_ref().unwrap(),
            first(&pres["_hi"], 1),
            d_mid[..1].to_vec(),
            Some(MID_FROM_HI),
        ));
    }
    let mid_spec = out.last_mut().unwrap();
    // The middle resource has two independently selected drawable slots.
    // Extending slot 0's distance alone leaves slot 1 without a body.
    if let &[higher] = mid_spec.lods.as_slice() {
        mid_spec.lods.push(higher);
        mid_spec.distances = d_mid;
        mid_spec
            .notes
            .push("Reused the higher-detail _mid mesh in the second slot".into());
    }
    // base
    if let Some(b) = &base {
        out.push(LevelSpec::new("", b, last(&pres[""]), d_base.clone(), None));
    } else if let Some(m) = &mid {
        out.push(LevelSpec::new(
            "",
            m,
            last(&pres["_mid"]),
            d_base.clone(),
            Some("base built from the GTA V _mid file lowest LOD (no base file)"),
        ));
    } else {
        out.push(LevelSpec::new(
            "",
            hi.as_ref().unwrap(),
            last(&pres["_hi"]),
            d_base.clone(),
            Some("temporary: base built from converted _hi geometry"),
        ));
    }
    Ok(out)
}

/// Point material texture references at the namespaced keys of the packaged textures (matched by GTA V
/// texture name, case-insensitive). Returns the unresolved references: source name -> key text.
pub fn rename_texture_refs(
    frag: &mut Fragment,
    keys: &[(String, u64)],
    report: &mut ConversionReport,
) -> Vec<(String, String)> {
    let by_name: Vec<(String, u64)> = {
        let mut m: Vec<(String, u64)> = vec![];
        for (k, v) in keys {
            let k = k.to_lowercase();
            if let Some(slot) = m.iter_mut().find(|(x, _)| *x == k) {
                slot.1 = *v;
            } else {
                m.push((k, *v));
            }
        }
        m
    };
    let lookup = |name: &str| by_name.iter().find(|(k, _)| k == name).map(|(_, v)| *v);
    let mut n = 0;
    let mut missing: Vec<(String, String)> = vec![];
    for sh in frag.drawable.shaders.iter_mut() {
        let Some(mat) = sh.material.as_mut() else {
            continue;
        };
        if let Some((eslot, diffuse)) =
            crate::gta6::lamp_lenses::shared_emissive_texture(mat, |src| lookup(src).is_some())
        {
            let name = diffuse
                .get("source_texture")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            mat.textures[eslot] = Some(diffuse);
            report.add(
                "approximation",
                "materials",
                format!("EmissiveTex shares DiffuseTex {name}"),
            );
        }
        for t in mat.textures.iter_mut().flatten() {
            let src = match t.get("source_texture") {
                Some(Value::Str(s)) if !s.is_empty() => s.clone(),
                Some(v) if !matches!(v, Value::None | Value::Str(_)) => py_str(v),
                _ => continue,
            };
            match lookup(&src.to_lowercase()) {
                None => {
                    let kk = match t.get("key64") {
                        Some(v) if v.as_int().is_some() && !matches!(v, Value::Bool(_)) => {
                            format!("{:016X}", v.as_int().unwrap())
                        }
                        Some(v) => py_str(v),
                        None => "None".into(),
                    };
                    if let Some(slot) = missing.iter_mut().find(|(k, _)| *k == src) {
                        slot.1 = kk;
                    } else {
                        missing.push((src, kk));
                    }
                }
                Some(k) => {
                    t.set("key64", Value::Int(k as i128));
                    t.set(
                        "source",
                        "V texture; key = RPF9 name hash of the add-on registration name",
                    );
                    n += 1;
                }
            }
        }
    }
    report.add(
        "info",
        "textures",
        format!("{n} texture references point at add-on texture keys"),
    );
    let mut sorted = missing.clone();
    sorted.sort();
    for (src, k) in &sorted {
        report.add(
            "unsupported",
            "textures",
            format!(
                "texture {src} (key {k}) is referenced but not in the supplied .ytd files (GTA V shared texture?); \
                 it is not packaged and stays unresolved"
            ),
        );
    }
    missing
}

/// Python `str(v)` for the scalar values used in messages.
pub fn py_str(v: &Value) -> String {
    match v {
        Value::None => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => crate::npcompat::py_float_repr(*f),
        Value::Str(s) => s.clone(),
        other => crate::value::short(other),
    }
}

/// Parsed `convert` arguments (rageconv/cli.py `convert` subcommand).
#[derive(Clone, Debug, Default)]
pub struct ConvertArgs {
    pub rider: Option<super::rider::Contacts>,
    pub driver_seat: Option<super::driver::Seat>,
    pub popup_door: Option<f32>,
    pub popup_pods: Option<super::popup::Pods>,
    pub emergency: super::emergency::Layout,
    pub paint: crate::paint_choice::PaintChoice,
    pub aircraft_entries: Option<crate::convert::entry::AircraftEntries>,
    pub plate: Option<crate::ir::Texture>,
    pub high_beams: Option<crate::skeleton::derive::HighBeams>,
    pub beams: crate::convert::signals::Beams,
    pub cabin_light: Option<crate::skeleton::derive::CabinLight>,
    pub tyres: Option<crate::convert::wheels::TyreFit>,
    /// How far inside of its wheel the front and the rear brakes have to sit, in metres.
    pub brake_inset: [f64; 2],
    pub door_hinges: bool,
    pub recover_physics: bool,
    pub group_draw_buckets: bool,
    pub no_panel_bounds: bool,
    pub sources: Vec<String>,
    pub out: String,
    pub ytd: Vec<String>,
    pub name: Option<String>,
    pub levels: bool,
    pub textures: String,
    pub texture_binding: Option<String>,
    pub derived_bones: String,
    pub secondary_color: Option<[u8; 3]>,
    pub keep_unmapped_lods: bool,
    pub mods: Vec<crate::convert::mods::ModAttachment>,
    pub livery: Option<String>,
    pub native_livery: Option<NativeLivery>,
    pub livery_paintable: Option<bool>,
    pub livery_bg: Option<[u8; 3]>,
    pub hidden_extras: std::collections::BTreeSet<String>,
    pub shells: Vec<String>,
    pub light_overrides: Option<crate::convert::light_overrides::LightOverridesFile>,
    pub material_overrides: Option<crate::convert::material_overrides::MaterialOverridesFile>,
}

const USAGE: &str = "usage: rageconv convert [-h] -o OUT [--ytd YTD] --name NAME [--levels] \
[--textures embedded] [--secondary-color RRGGBB] [--texture-binding {reference,object}] \
[--group-draw-buckets] [--no-panel-bounds] [--shell SHELL] \
[--derived-bones {native,keep-hierarchy,off}] [--keep-unmapped-lods] sources [sources ...]";

fn parse_rgb(text: &str) -> Result<[u8; 3], String> {
    let v = text.strip_prefix('#').unwrap_or(text);
    if v.len() != 6 || !v.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("expected an RGB colour such as CC6024".into());
    }
    let b = |i: usize| u8::from_str_radix(&v[i..i + 2], 16).unwrap();
    Ok([b(0), b(2), b(4)])
}

impl ConvertArgs {
    fn embedded() -> Self {
        Self { textures: "embedded".into(), derived_bones: "native".into(), ..Default::default() }
    }

    fn check_inputs(&self) -> Result<(), String> {
        if self.sources.is_empty() {
            return Err("the following arguments are required: sources".into());
        }
        if let Some(name) = &self.name {
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
                return Err("Use only letters, numbers, underscores and hyphens in the model name".into());
            }
        }
        Ok(())
    }

    /// Workshop packages all levels directly, without a CLI output directory.
    pub fn workshop(name: &str, sources: Vec<String>, ytd: Vec<String>) -> Result<Self, String> {
        let args = Self { name: Some(name.into()), sources, ytd, levels: true, ..Self::embedded() };
        args.check_inputs()?;
        Ok(args)
    }
}

/// argparse-compatible parsing of `convert` arguments (after the subcommand name).
pub fn parse_convert_args(args: &[String]) -> Result<ConvertArgs, String> {
    let mut a = ConvertArgs::embedded();
    let mut out = None;
    let mut i = 0;
    let choice = |opt: &str, v: &str, choices: &[&str]| -> Result<String, String> {
        if choices.contains(&v) {
            Ok(v.to_string())
        } else {
            let c = choices
                .iter()
                .map(|c| format!("'{c}'"))
                .collect::<Vec<_>>()
                .join(", ");
            Err(format!(
                "argument {opt}: invalid choice: '{v}' (choose from {c})"
            ))
        }
    };
    while i < args.len() {
        let arg = args[i].as_str();
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (arg, None),
        };
        let mut value = |name: &str| -> Result<String, String> {
            if let Some(v) = inline.clone() {
                return Ok(v);
            }
            i += 1;
            args.get(i)
                .cloned()
                .ok_or_else(|| format!("argument {name}: expected one argument"))
        };
        match flag {
            "-o" | "--out" => out = Some(value("-o/--out")?),
            "--ytd" => a.ytd.push(value("--ytd")?),
            "--name" => a.name = Some(value("--name")?),
            "--levels" => a.levels = true,
            "--group-draw-buckets" => a.group_draw_buckets = true,
            "--recover-physics" => a.recover_physics = true,
            "--door-hinges" => a.door_hinges = true,
            "--no-panel-bounds" => a.no_panel_bounds = true,
            "--keep-unmapped-lods" => a.keep_unmapped_lods = true,
            "--shell" => a.shells.push(value("--shell")?),
            "--textures" => {
                a.textures = choice("--textures", &value("--textures")?, &["pack", "embedded"])?
            }
            "--texture-binding" => {
                a.texture_binding = Some(choice(
                    "--texture-binding",
                    &value("--texture-binding")?,
                    &["reference", "object"],
                )?)
            }
            "--derived-bones" => {
                a.derived_bones = choice(
                    "--derived-bones",
                    &value("--derived-bones")?,
                    &["native", "keep-hierarchy", "off"],
                )?
            }
            "--secondary-color" => {
                let v = value("--secondary-color")?;
                a.secondary_color =
                    Some(parse_rgb(&v).map_err(|e| format!("argument --secondary-color: {e}"))?)
            }
            s if s.starts_with('-') && s.len() > 1 => {
                return Err(format!("unrecognized arguments: {s}"))
            }
            s => a.sources.push(s.to_string()),
        }
        i += 1;
    }
    a.check_inputs()?;
    a.out = out.ok_or("the following arguments are required: -o/--out")?;
    Ok(a)
}

#[cfg(test)]
mod parse_tests {
    use super::parse_convert_args;

    #[test]
    fn shell_option_is_repeatable() {
        let a = parse_convert_args(&[
            "a.yft".into(), "--name".into(), "a_gta5".into(), "-o".into(), "out".into(),
            "--shell".into(), "s1.yft".into(), "--shell".into(), "s2.yft".into(),
        ]).unwrap();
        assert_eq!(a.shells, ["s1.yft", "s2.yft"]);
    }

    #[test]
    fn shell_option_accepts_equals_form() {
        let a = parse_convert_args(&[
            "a.yft".into(), "--name".into(), "a_gta5".into(), "-o".into(), "out".into(),
            "--shell=s3.yft".into(),
        ]).unwrap();
        assert_eq!(a.shells, ["s3.yft"]);
    }
}

/// CLI entry point: `rageconv convert ...`. Exit codes follow the Python CLI: 0 validation PASS, 1 FAIL or
/// conversion error, 2 usage error.
pub fn main_cli(args: Vec<String>) -> i32 {
    let usage_err = |msg: &str| {
        eprintln!("{USAGE}");
        eprintln!("rageconv convert: error: {msg}");
        2
    };
    match args.first().map(String::as_str) {
        Some("convert") => {}
        Some("-h") | Some("--help") | None => {
            eprintln!(
                "usage: rageconv convert ...  (the Rust port implements the convert command)"
            );
            return if args.is_empty() { 2 } else { 0 };
        }
        Some(other) => {
            eprintln!("rageconv: error: the Rust port implements only `convert` (got {other:?})");
            return 2;
        }
    }
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return 0;
    }
    let a = match parse_convert_args(&args[1..]) {
        Ok(a) => a,
        Err(e) => return usage_err(&e),
    };
    cmd_convert(&a)
}

/// `ConversionResult`
pub struct ConversionResult<R = Vec<u8>> {
    pub resource: R,
    pub inflated_cpu: usize,
    pub inflated_gpu: usize,
    pub texture_keys: Vec<(String, u64)>,
    pub report: ConversionReport,
    pub timings: Vec<(String, f64)>,
    pub validation: Option<crate::validate::structural::ValidationReport>,
    pub stats: Dict,
}

/// The standalone converter emits stored resources. Workshop needs the two
/// original buffers for native registration and its loose vehicle package.
trait LevelOutput: Sized + Send {
    fn encode(syn: &mut Synthesis, order: &str) -> Result<Self, String>;
    fn sizes(&self) -> Result<(usize, usize), String>;
    fn validate(&mut self, keys: &HashSet<u64>, reg: Option<&Registry>) -> Result<ValidationReport, String>;
}

impl LevelOutput for Vec<u8> {
    fn encode(syn: &mut Synthesis, order: &str) -> Result<Self, String> {
        syn.write(order, 9)
    }
    fn sizes(&self) -> Result<(usize, usize), String> {
        let r = crate::container::rsc8::Rsc8::parse(self)?;
        Ok((r.cpu_pages.iter().map(Vec::len).sum(), r.gpu_pages.iter().map(Vec::len).sum()))
    }
    fn validate(&mut self, keys: &HashSet<u64>, reg: Option<&Registry>) -> Result<ValidationReport, String> {
        Ok(structural::validate_bytes(self, Some(keys), reg, "<bytes>"))
    }
}

impl LevelOutput for Built {
    fn encode(syn: &mut Synthesis, order: &str) -> Result<Self, String> {
        syn.build(order)
    }
    fn sizes(&self) -> Result<(usize, usize), String> {
        Ok((self.cpu.len(), self.gpu.len()))
    }
    fn validate(&mut self, keys: &HashSet<u64>, reg: Option<&Registry>) -> Result<ValidationReport, String> {
        structural::validate_parts(&mut self.cpu, &mut self.gpu, &self.pages, keys, reg)
    }
}

/// Options of `convert` (Python keyword arguments).
#[derive(Clone, Debug)]
pub struct ConvertOptions {
    pub rider: Option<super::rider::Contacts>,
    pub driver_seat: Option<super::driver::Seat>,
    pub popup_door: Option<f32>,
    pub popup_pods: Option<super::popup::Pods>,
    pub emergency: super::emergency::Layout,
    pub paint: crate::paint_choice::PaintChoice,
    pub plate_mounts: super::plates::Mounts,
    pub aircraft_entries: Option<crate::convert::entry::AircraftEntries>,
    pub plate: Option<crate::ir::Texture>,
    pub high_beams: Option<crate::skeleton::derive::HighBeams>,
    pub beams: crate::convert::signals::Beams,
    pub cabin_light: Option<crate::skeleton::derive::CabinLight>,
    pub tyres: Option<crate::convert::wheels::TyreFit>,
    /// How far inside of its wheel the front and the rear brakes have to sit, in metres.
    pub brake_inset: [f64; 2],
    pub group_draw_buckets: bool,
    pub no_panel_bounds: bool,
    pub door_hinges: bool,
    pub recover_physics: bool,
    pub window_movers: Vec<crate::gta6::window_collision::WindowMover>,
    /// Joints of all detail files of the car.
    pub shared_rig: Option<SharedRig>,
    /// Textures of the car, if several levels use them.
    pub shared_textures: Option<crate::textures::embedded::SharedTextures>,
    pub validate: bool,
    pub order: String,
    pub name: Option<String>,
    pub level: Option<String>,
    pub lods: Option<Vec<usize>>,
    pub lod_distances: Option<Vec<f64>>,
    pub prune_shaders: Option<bool>,
    pub approximation: Option<String>,
    pub textures: String,
    pub texture_binding: Option<String>,
    pub derived_bones: String,
    pub secondary_color: Option<[u8; 3]>,
    pub mods: Vec<crate::convert::mods::ModAttachment>,
    pub mod_cache: Option<crate::convert::mods::ModCache>,
    pub livery: Option<String>,
    pub native_livery: Option<NativeLivery>,
    pub livery_paintable: Option<bool>,
    pub livery_bg: Option<[u8; 3]>,
    pub hidden_extras: std::collections::BTreeSet<String>,
    pub shells: Vec<PathBuf>,
    pub light_overrides: Option<crate::convert::light_overrides::LightOverridesFile>,
    pub material_overrides: Option<crate::convert::material_overrides::MaterialOverridesFile>,
}

impl Default for ConvertOptions {
    fn default() -> Self {
        ConvertOptions {
            driver_seat: None,
            rider: None,
            paint: Default::default(),
            light_overrides: None,
            material_overrides: None,
            group_draw_buckets: false,
            recover_physics: false,
            door_hinges: false,
            no_panel_bounds: false,
            window_movers: vec![],
            shared_rig: None,
            shared_textures: None,
            cabin_light: None,
            tyres: None,
            brake_inset: [0.; 2],
            plate: None,
            plate_mounts: Default::default(),
            high_beams: None,
            popup_door: None,
            popup_pods: None,
            emergency: Default::default(),
            beams: Default::default(),
            aircraft_entries: None,
            validate: true,
            order: "canonical".into(),
            name: None,
            level: None,
            lods: None,
            lod_distances: None,
            prune_shaders: None,
            approximation: None,
            textures: "pack".into(),
            texture_binding: None,
            derived_bones: "native".into(),
            secondary_color: None,
            mods: vec![],
            mod_cache: None,
            livery: None,
            native_livery: None,
            livery_paintable: None,
            livery_bg: None,
            hidden_extras: Default::default(),
            shells: vec![],
        }
    }
}

fn stem_of(p: &str) -> String {
    Path::new(p).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

fn prepare_body(mut g5: Body, yft: &str, o: &ConvertOptions, report: &mut ConversionReport) -> Result<Body, String> {
    crate::convert::mods::apply_mods(&mut g5.fragment, yft, &o.mods, o.mod_cache.as_ref(), report)?;
    crate::convert::mods::hide_bones(&mut g5.fragment, &o.hidden_extras);
    let stem = std::path::Path::new(yft).file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    if super::fixed_glass::split_windows(stem.trim_end_matches("_hi"), &mut g5.fragment.drawable).changed {
        report.add("info", "geometry", "Separated fixed glass from sliding door windows");
    }
    for (li, lod) in g5.fragment.drawable.lods.iter_mut().enumerate() {
        let Some(lod) = lod else { continue };
        for (mi, model) in lod.models.iter_mut().enumerate() {
            let skipped = omit_empty_batches(&mut model.geometries);
            if skipped > 0 {
                report.add("approximation", "geometry",
                    format!("LOD {li} model {mi}: skipped {skipped} empty or point-collapsed geometry batches"));
            }
        }
    }
    for level in crate::convert::strays::remove_stray_triangles(&mut g5.fragment.drawable) {
        report.add("approximation", "geometry", format!("LOD {level}: removed isolated triangle far outside the vehicle"));
    }
    if crate::convert::extras::align_engine_frame(&mut g5.fragment).is_some() {
        report.add("approximation", "geometry", "Rebased reversed engine pivot on the engine bay marker");
    }
    if crate::convert::extras::restore_paired_lights(&mut g5.fragment).is_some() {
        report.add("approximation", "geometry", "Separated coincident rear lights into left and right emitters");
    }
    for part in crate::convert::extras::repair_mirrored_attachments(&mut g5.fragment) {
        report.add("approximation", "geometry", format!("Restored mirrored attachment: {part}"));
    }
    for extra in crate::convert::extras::resolve_painted_extras(&mut g5.fragment, yft) {
        report.add("approximation", "extras", format!("Omitted duplicate finish on coincident extra: {extra}"));
    }
    for extra in crate::convert::extras::omit_grounded_extras(&mut g5.fragment, yft)? {
        report.add("approximation", "extras", format!("Omitted script extra below both tyres: {extra}"));
    }
    for j in crate::convert::chunks::join_chunked_geometries(&mut g5.fragment)? {
        report.add("info", "geometry", format!(
            "LOD {} model {}: joined exporter-split body geometries ({} -> {})", j.lod, j.model, j.before, j.after));
    }
    let sheets = crate::convert::ground::drop_ground_projections(&mut g5.fragment)?;
    if sheets > 0 {
        report.add("approximation", "geometry", format!("Omitted {sheets} triangles of light patterns on the ground"));
    }
    let raised = crate::convert::lamp_glass::raise_glass_off_panels(&mut g5.fragment);
    if raised > 0 {
        report.add("approximation", "geometry", format!("Raised {raised} glass triangles off the panel they lie on"));
    }
    let count = o.emergency.bind(&mut g5.fragment.drawable)?;
    if count > 0 {
        report.add("info", "lights", format!("Bound {count} emergency lamp triangles"));
    }
    if o.derived_bones == "native" {
        if let Some(seat) = o.driver_seat {
            seat.apply(&mut g5.fragment.drawable, report);
        }
        let glowing = crate::convert::glowing::lamps_from_glowing_materials(&mut g5.fragment)?;
        if glowing > 0 {
            report.add(
                "approximation",
                "lights",
                format!("{glowing} glowing triangles next to the lamps became lamps"),
            );
        }
        for (joint, n) in crate::convert::signals::place_signals(&mut g5.fragment, o.beams)? {
            report.add("info", "lights", format!("{n} front or mirror lamp triangles light up with {joint}"));
        }
        let tails = crate::convert::tail_lamps::place_tail_lamps(&mut g5.fragment)?;
        if tails > 0 {
            report.add("approximation", "lights", format!("{tails} always glowing triangles are the tail lamps"));
        }
    }
    for (joint, n) in crate::convert::lamps::bind_lamps_to_joints(&mut g5.fragment, o.derived_bones == "native")? {
        report.add("info", "lights", format!("{n} lamp triangles moved to {joint}"));
    }
    if let Some(overrides) = &o.light_overrides {
        let n = crate::convert::light_overrides::apply_overrides(&mut g5.fragment, overrides)?;
        if n > 0 {
            report.add("info", "lights", format!("Applied {n} custom light overrides"));
        }
    }
    let parted = crate::convert::lamp_glass::part_lamps_from_glass(&mut g5.fragment);
    if parted > 0 {
        report.add("approximation", "lights", format!("Moved {parted} lamp triangles off the glass they lie on"));
    }
    if let Some(pods) = &o.popup_pods {
        super::mods::split_pods(&mut g5.fragment, pods, o.high_beams.as_ref())?;
    }
    if let Some(degrees) = o.popup_door {
        crate::gta6::popup_door::convert(&mut g5.fragment, degrees)?;
    }
    Ok(g5)
}

type Sockets = Option<Vec<(String, String)>>;

/// Move the pilot sockets of an aircraft to the axes of the game's own.
fn fit_sockets(g5: &mut Body, yft: &str, o: &ConvertOptions) -> Result<Sockets, String> {
    if o.derived_bones != "native" {
        return Ok(None);
    }
    crate::convert::gunship::fit_sockets(&mut g5.fragment, &crate::convert::gunship::pilot_slots(Path::new(yft)))
}

/// The options that decide the joints of a body.
fn rig_options(yft: &str, o: &ConvertOptions) -> PrepareOptions {
    PrepareOptions {
        plate_mounts: o.plate_mounts.clone(),
        recover_physics: o.recover_physics,
        window_movers: o.window_movers.clone(),
        cabin_light: o.cabin_light,
        tyres: o.tyres,
        brake_inset: o.brake_inset,
        high_beams: o.high_beams,
        beams: o.beams,
        aircraft_entries: o.aircraft_entries,
        derived_bones: o.derived_bones.clone(),
        tank: crate::convert::tank::tank_source(Path::new(yft)),
        shared_rig: o.shared_rig.clone(),
        material_overrides: o.material_overrides.clone(),
        ..Default::default()
    }
}

fn plate_faces(drawable: &mut crate::ir::Drawable, yft: &str, plan: &[LevelSpec]) -> Result<Vec<super::plates::Face>, String> {
    let slots: Vec<_> = plan.iter().filter(|sp| sp.source == yft)
        .flat_map(|sp| sp.lods.iter().copied()).collect();
    Ok(super::plates::select(drawable, &slots)?.into_iter().flatten().collect())
}

/// Inspect only the body levels Workshop would package, without generating any assets.
pub fn supports_plate(sources: &[String]) -> Result<bool, String> {
    // Read each file once. Only retain bodies with a candidate shader for the
    // geometry check, after the level planner chooses the actual source slots.
    let mut candidates = BTreeMap::new();
    let plan = plan_levels(sources, false, &mut |yft| {
        let body = Body::read(Path::new(yft))?;
        let drawable = &body.fragment.drawable;
        let slots = populated_slots(drawable);
        if drawable.shaders.iter().any(super::plates::plate_shader) {
            candidates.insert(yft.to_owned(), body);
        }
        Ok(slots)
    })?;
    for level in &plan {
        let yft = level.source.as_str();
        if let Some(body) = candidates.remove(yft) {
            let mut body = prepare_body(body, yft, &ConvertOptions::default(), &mut ConversionReport::default())?;
            if !plate_faces(&mut body.fragment.drawable, yft, &plan)?.is_empty() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Adds the joints of the next file. `search` makes them again with the best places for the plate lamps, which only
/// matters if none of the files before has both lamps.
fn add_rig(
    shared: &mut Option<SharedRig>, mut own: SharedRig, search: impl FnOnce() -> Result<SharedRig, String>,
) -> Result<(), String> {
    let Some(rig) = shared else {
        *shared = Some(own);
        return Ok(());
    };
    if crate::skeleton::plate_lamp::unplaced(&rig.skeleton.bones, &own.skeleton.bones) {
        own = search()?;
    }
    rig.add(&own.skeleton.bones).map(drop)
}

#[test]
fn plate_lamps_come_from_the_first_file_that_has_both() {
    use crate::skeleton::derive::{derive_for_file, plate_tests::{bone, car, quad, rear_plate}, worlds_any};
    let file = |lamp: Option<[f32; 3]>, search: bool| {
        let mut bones = vec![bone("chassis", -1, [0.; 3]), bone("boot", 0, [0., -1.8, 0.7])];
        bones.extend(lamp.map(|[x, y, z]| bone("platelight", 1, [x, y + 1.8, z - 0.7])));
        let trim = quad(1, 0, [[-1., -2.36, 0.475], [1., -2.36, 0.475], [1., -2.36, 0.9], [-1., -2.36, 0.9]]);
        let d = car(vec![rear_plate(1), trim], bones);
        let (skeleton, _) = derive_for_file(
            d.skeleton.as_ref().unwrap(), "native", Some(&d), None, None, None, search).unwrap();
        SharedRig { skeleton, limits: None, steering_rim: None }
    };
    let lamps = |rig: &SharedRig| -> Vec<(String, [f64; 3])> {
        let worlds = worlds_any(&rig.skeleton.bones).unwrap();
        let mut found: Vec<_> = rig.skeleton.bones.iter().zip(worlds)
            .filter(|(b, _)| b.name.starts_with("platelight"))
            .map(|(b, w)| (b.name.clone(), [0, 1, 2].map(|k| (w[k][3] * 1e4).round()))).collect();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    };
    let at_plate = Some([0., -2.31, 0.46]);
    let best = lamps(&file(at_plate, true));
    assert_eq!(best.len(), 2);
    // Without the search the lamps are only placeholders.
    assert_ne!(lamps(&file(at_plate, false)), best);

    let join = |first: Option<[f32; 3]>| {
        let mut searches = 0;
        let mut rig = Some(file(first, true));
        // The third file must not search again.
        for _ in 0..2 {
            add_rig(&mut rig, file(at_plate, false), || { searches += 1; Ok(file(at_plate, true)) }).unwrap();
        }
        (searches, lamps(&rig.unwrap()))
    };
    assert_eq!(join(at_plate), (0, best.clone()));
    assert_eq!(join(None), (1, best.clone()));
    // A lamp away from the plate has no twin. Only the twin comes from the next file.
    let (searches, got) = join(Some([0., -2.6, 0.46]));
    assert_eq!((searches, got.len(), &got[1]), (1, 2, &best[1]));
}

/// The joints of all detail files together. The finest file comes first and decides where they are.
/// Picked parts have to be on the body here, because they can add joints.
fn share_rig(
    sources: &[&str], bodies: &BodySources, o: &ConvertOptions, plan: &[LevelSpec],
) -> Result<(SharedRig, super::plates::Mounts), String> {
    let prepare = |i: usize, yft: &str| -> Result<(Body, SharedRig), String> {
        let body = bodies.get(Path::new(yft))?.clone();
        let mut g5 = prepare_body(body, yft, o, &mut ConversionReport::default())?;
        fit_sockets(&mut g5, yft, o)?;
        // The first file usually places the plate lamps for all of them.
        let options = PrepareOptions { skip_plate_search: i > 0, ..rig_options(yft, o) };
        let own = own_rig(&g5.fragment, &options)?;
        Ok((g5, own))
    };
    let prepared: Vec<_> = std::thread::scope(|scope| {
        let prepare = &prepare;
        let threads: Vec<_> = sources.iter().enumerate()
            .map(|(i, &yft)| scope.spawn(move || prepare(i, yft))).collect();
        threads.into_iter()
            .map(|t| t.join().unwrap_or_else(|_| Err("Joint preparation thread panicked".into())))
            .collect()
    });
    let mut faces = vec![];
    let mut shared: Option<SharedRig> = None;
    for (&yft, prepared) in sources.iter().zip(prepared) {
        let (mut g5, own) = prepared?;
        add_rig(&mut shared, own, || own_rig(&g5.fragment, &rig_options(yft, o)))?;
        if o.plate.is_some() {
            faces.extend(plate_faces(&mut g5.fragment.drawable, yft, plan)?);
        }
    }
    let mut rig = shared.ok_or("no GTA V body sources")?;
    let mut mounts = super::plates::Mounts::default();
    if o.plate.is_some() {
        if faces.is_empty() { return Err("This model has no supported plate surface.".into()); }
        mounts = super::plates::Mounts::overlapping(&rig.skeleton, &faces)?;
        mounts.apply(&mut rig.skeleton);
    }
    Ok((rig, mounts))
}

/// Convert one GTA V body file into one GTA VI detail-level resource (`convert`).
pub fn convert(yft: &str, ytds: &[String], o: &ConvertOptions) -> Result<ConversionResult, String> {
    convert_level(yft, Body::read(Path::new(yft))?, ytds, o, &mut BodyLevels::default(), None)
}

/// The converted body of the finest level and its textures.
type HighBody = (Fragment, Vec<crate::ir::Texture>);

#[derive(Default)]
struct BodyLevels {
    rig: Option<crate::skeleton::translate::TranslatedSkeleton>,
    near: Option<(String, usize)>,
    /// How the _hi level hands its body to the _mid level, which is converted at the same time.
    send_high: Option<Sender<HighBody>>,
    high: Option<Receiver<HighBody>>,
}

// The near _mid slot can be visible right up to the door. When both
// slots would duplicate a reduced base mesh, use the converted high body
// for the first slot. Its physics and glass draw IDs refer to model 0.
fn fill_near_slot(
    mid: &mut Fragment, textures: &mut Vec<crate::ir::Texture>,
    mut high: Fragment, high_textures: Vec<crate::ir::Texture>,
) -> bool {
    let (h, m) = (&mut high.drawable, &mut mid.drawable);
    let (Some(a), Some(b)) = (&h.skeleton, &m.skeleton) else { return false };
    if a.bones.len() != b.bones.len() || !a.bones.iter().zip(&b.bones).all(|(a, b)| {
        a.name == b.name && a.parent == b.parent && a.translation == b.translation
            && a.rotation == b.rotation && a.scale == b.scale
    }) {
        return false;
    }
    let (Some(Some(near)), [Some(first), Some(_), ..]) = (h.lods.first_mut(), m.lods.as_slice()) else {
        return false;
    };
    let indices = |l: &crate::ir::Lod| l.models.iter().flat_map(|m| &m.geometries)
        .map(|g| g.indices.size()).sum::<usize>();
    if indices(near) <= indices(first) {
        return false;
    }
    // A YFT can supply embedded textures in addition to the common YTD.
    // Don't combine conflicting dictionaries under the same texture keys.
    let mut extra = vec![];
    for t in high_textures {
        if let Some(other) = textures.iter().find(|x| x.key64 == t.key64) {
            // Colour-slot sRGB relabelling only changes the DXGI number; the payload matches.
            let twin = crate::textures::formats::srgb_twin(other.dxgi_format) == Some(t.dxgi_format)
                || crate::textures::formats::srgb_twin(t.dxgi_format) == Some(other.dxgi_format);
            if other.name != t.name || (other.dxgi_format != t.dxgi_format && !twin)
                || other.width != t.width || other.height != t.height || other.mips != t.mips {
                return false;
            }
        } else {
            extra.push(t);
        }
    }
    textures.extend(extra);
    near.distance = first.distance;
    let mut far = m.lods[1].take().unwrap();
    for g in far.models.iter_mut().flat_map(|m| &mut m.geometries) {
        g.shader_index += h.shaders.len() as i64;
    }
    h.shaders.append(&mut m.shaders);
    h.lods.truncate(1);
    h.lods.push(Some(far));
    // Let synth derive bounds from both sets of geometry.
    h.bbox_min = None;
    h.bbox_max = None;
    h.bounding_sphere = None;
    *mid = high;
    true
}

#[cfg(test)]
mod near_slot_tests {
    use super::fill_near_slot;
    use crate::ir::{Bone, Fragment, Geometry, Lod, Model, Shader, Skeleton, Texture};
    use crate::value::NdArray;

    fn body(indices: usize, distances: &[f64]) -> Fragment {
        let mut f = Fragment::default();
        f.drawable.skeleton = Some(Skeleton {
            bones: vec![Bone { name: "chassis".into(), ..Default::default() }],
            ..Default::default()
        });
        f.drawable.shaders = vec![Shader::default()];
        for &distance in distances {
            let geometry = Geometry {
                indices: NdArray::from_u16(vec![indices], &vec![0; indices]),
                ..Default::default()
            };
            let model = Model { geometries: vec![geometry], ..Default::default() };
            f.drawable.lods.push(Some(Lod { models: vec![model], distance, ..Default::default() }));
        }
        f
    }

    #[test]
    fn detailed_first_slot_keeps_glass_owner_and_far_shader() {
        let mut mid = body(3, &[30., 9998.]);
        let mut high = body(6, &[15.]);
        high.extras.set("vehicle_glass_raw", "high");
        let mut textures = vec![Texture { key64: Some(1), ..Default::default() }];
        let mut from_high = textures.clone();
        from_high.push(Texture { key64: Some(2), ..Default::default() });
        assert!(fill_near_slot(&mut mid, &mut textures, high, from_high));
        assert_eq!(textures.len(), 2);
        assert_eq!(mid.extras.get("vehicle_glass_raw").unwrap().as_str(), Some("high"));
        let slots: Vec<_> = mid.drawable.lods.iter().flatten().map(|l| {
            let g = &l.models[0].geometries[0];
            (l.distance, g.indices.size(), g.shader_index)
        }).collect();
        assert_eq!(slots, [(30., 6, 0), (9998., 3, 1)]);
    }

    #[test]
    fn incompatible_near_source_keeps_both_original_slots() {
        let mut mid = body(3, &[30., 9998.]);
        let mut high = body(6, &[15.]);
        let mut textures = vec![Texture { key64: Some(1), ..Default::default() }];
        let mut other = textures.clone();
        other[0].mips.push(vec![123]);
        assert!(!fill_near_slot(&mut mid, &mut textures, high.clone(), other));
        high.drawable.skeleton.as_mut().unwrap().bones[0].name = "other".into();
        assert!(!fill_near_slot(&mut mid, &mut textures, high, vec![]));
        assert!(!fill_near_slot(&mut mid, &mut textures, body(3, &[15.]), vec![]));
        assert_eq!(mid.drawable.lods.iter().flatten().count(), 2);
        assert_eq!(mid.drawable.shaders.len(), 1);
        assert!(textures[0].mips.is_empty());
    }

    #[test]
    fn srgb_twin_format_difference_does_not_block_the_near_slot() {
        // The _hi textures are relabelled to sRGB before levels.high is captured, so the
        // same YTD texture reaches the guard as 87 on _mid and 91 on _hi. Payload is identical.
        let mut mid = body(3, &[30., 9998.]);
        let high = body(6, &[15.]);
        let tex = |dxgi: i64| Texture {
            key64: Some(1), name: Some("lamp".into()), width: 4, height: 4,
            mips: vec![vec![7; 16]].into(), dxgi_format: dxgi, ..Default::default()
        };
        let mut textures = vec![tex(87)];
        assert!(fill_near_slot(&mut mid, &mut textures, high, vec![tex(91)]));
    }
}

fn convert_level<R: LevelOutput>(
    yft: &str, body: Body, ytds: &[String], o: &ConvertOptions,
    levels: &mut BodyLevels, resource_suffix: Option<&str>,
) -> Result<ConversionResult<R>, String> {
    use std::time::Instant;
    if o.textures != "pack" && o.textures != "embedded" {
        return Err(format!("textures must be 'pack' or 'embedded', not '{}'", o.textures));
    }
    let binding = o.texture_binding.clone().unwrap_or_else(|| {
        if o.textures == "embedded" { "object".into() } else { "reference".into() }
    });
    if binding != "reference" && binding != "object" {
        return Err(format!("texture_binding must be 'reference' or 'object', not '{binding}'"));
    }
    if binding != "reference" && o.textures != "embedded" {
        return Err("texture_binding 'object' needs textures='embedded' (pack textures are bound by reference)".into());
    }
    if o.textures == "embedded" && o.name.is_none() {
        return Err("embedded textures need an add-on model name (keys live in the '<name>/<texture>' namespace)".into());
    }
    if o.textures == "pack" {
        return Err("textures='pack' (external .ttpf) is not implemented by the Rust port; use --textures embedded".into());
    }
    let mut report = ConversionReport::default();
    let mut t_: Vec<(String, f64)> = vec![];
    let suffix = o.level.clone().unwrap_or_else(|| level_suffix(yft));
    let resource_suffix = resource_suffix.unwrap_or(&suffix);
    if let Some(a) = &o.approximation {
        report.add("approximation", "levels", a.clone());
    }
    let t = Instant::now();
    let mut g5 = prepare_body(body, yft, o, &mut report)?;
    t_.push(("read_gta5".into(), t.elapsed().as_secs_f64()));
    let extra_shader_records = crate::convert::shell::attach_shells(
        &mut g5.fragment, &o.shells, Path::new(yft), &mut report);
    let t = Instant::now();
    let mut texs = match &o.shared_textures {
        Some(shared) => shared.take(ytds, o.name.as_deref(), &mut report)?,
        None => crate::textures::embedded::prepare_textures(ytds, o.name.as_deref(), Some(&mut report))?,
    };
    // Match gallery precedence. A YTD overrides a same-named drawable texture.
    for t in std::mem::take(&mut g5.fragment.drawable.embedded_textures) {
        let Some(name) = t.name.as_deref().filter(|n| !n.is_empty()) else { continue };
        if t.mips.first().is_none_or(Vec::is_empty)
            || texs.iter().any(|tx| tx.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(name)))
        {
            continue;
        }
        if let Some(tx) = crate::textures::embedded::prepare_texture(t, o.name.as_deref(), Some(&mut report)) {
            texs.push(tx);
        }
    }
    crate::textures::embedded::append_shared_textures(&mut texs, o.name.as_deref(), Some(&mut report));
    crate::textures::embedded::resolve_mesh_colours(&g5.fragment.drawable.shaders, &mut texs, &mut report);
    // A8 has no RGB channels. Give the solid black placeholder explicit RGB
    // before it is used as diffuse colour. Leave masks with coverage intact.
    for tex in &mut texs {
        if tex.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case("black"))
            && (tex.dxgi_format, tex.width, tex.height, tex.depth) == (65, 4, 4, 1)
            && tex.mips.first().is_some_and(|m| m.as_slice() == [255; 16])
        {
            tex.dxgi_format = 72;
            tex.mip_count = 1;
            tex.mips = vec![vec![0; 8]].into();
        }
    }
    let full_stem = stem_of(yft);
    let model = full_stem.strip_suffix(level_suffix(yft).as_str()).unwrap_or(&full_stem).to_string();
    let name = o.name.as_deref().unwrap_or(&model);
    let source = Path::new(yft);
    let folder = source.parent().unwrap_or(Path::new(""));
    if let Some(colour) = crate::preview_style::trim_light_colour(folder, &model) {
        crate::convert::glowing::tint_door_lights(&mut g5.fragment.drawable, colour);
    }
    let shaders = &mut g5.fragment.drawable.shaders;
    let solids = crate::textures::draw_plain_meshes(shaders, name, |key| {
        texs.iter().find(|t| t.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(key)))
    });
    texs.extend(solids);
    crate::textures::material_colour::draw_plain_glass(shaders, &mut texs, name);
    crate::textures::material_colour::multiply_material_colours(shaders, &mut texs, name, &mut report);
    crate::textures::material_colour::premultiply_emissive_alpha(shaders, &mut texs, name, &mut report);
    for (lamp, colour) in crate::convert::lens_colour::colour_lamps(&mut g5.fragment.drawable, &mut texs, name) {
        report.add("approximation", "lights", format!("{lamp}: colour {colour:?} of what lies behind the lens"));
    }
    // prepare_textures returns one texture per name, so keys cannot collide here.
    let mut keys: Vec<(String, u64)> = texs
        .iter()
        .map(|tx| (tx.name.clone().unwrap_or_else(|| "None".into()), tx.key64.unwrap_or(0)))
        .collect();
    t_.push(("textures".into(), t.elapsed().as_secs_f64()));
    let t = Instant::now();
    let bone_names: Vec<String> = {
        let mut v: Vec<String> = g5
            .fragment
            .drawable
            .skeleton
            .as_ref()
            .map(|s| s.bones.iter().map(|b| b.name.to_lowercase()).collect())
            .unwrap_or_default();
        v.sort();
        v.dedup();
        v
    };
    let boat = crate::preview_style::watercraft(folder, &model, &bone_names);
    let aircraft = crate::preview_style::aircraft(folder, &model, &bone_names);
    let fixed_wing = aircraft && bone_names.iter().any(|b| b == "wing_l")
        && bone_names.iter().any(|b| b == "wing_r");
    let mut assets: std::collections::HashMap<String, crate::ir::Texture> = std::collections::HashMap::new();
    for tx in &texs {
        assets.insert(tx.name.clone().unwrap_or_else(|| "None".into()).to_lowercase(), tx.clone());
    }
    let (mut factory, local) = crate::preview_style::resolve_paint(
        folder, &model, o.paint, &g5.fragment.drawable, &assets, o.livery.as_deref(),
    )?;
    let bike = crate::preview_style::motorcycle(folder, &model, &bone_names);
    if o.secondary_color.is_some() { factory.secondary = None; }
    let authored = factory.primary.map(|p| p.rgb);
    let secondary_paint = factory.secondary.map(|p| p.rgb);
    let picked = o.paint.colour();
    if let Some(row) = factory.row {
        report.add("info", "materials", format!("Factory row {row}, primary {:?}, secondary {:?}", factory.primary, factory.secondary));
    }
    // Leave the panels on the native paint so they can be resprayed, unless artwork has to be blended into the colour.
    let repaintable = o.paint == crate::paint_choice::PaintChoice::Unlocked && authored.is_some()
        && crate::materials::mapping::paint_layers(&g5.fragment.drawable, &assets).is_empty()
        && local.liveries.is_empty();
    let primary = picked.or(authored).filter(|_| !repaintable);
    if repaintable {
        factory.primary = None;
        factory.pearl = None;
        report.add("info", "materials", "Primary colour left on repaintable native paint");
    }
    let mut bake = |[r, g, b]: [u8; 3]| {
        let name = format!("rvc_paint_{r:02x}{g:02x}{b:02x}");
        let hash = crate::hashes::joaat(&name) as i64;
        if !texs.iter().any(|t| t.name_hash == Some(hash)) {
            let key = crate::hashes::name_hash(&format!("{}/{name}", o.name.as_deref().unwrap_or(&model)).to_lowercase());
            let quantize = |v: u8, max: u16| (v as u16 * max + 127) / 255;
            let endpoint = quantize(r, 31) << 11 | quantize(g, 63) << 5 | quantize(b, 31);
            let mut block = vec![0; 8];
            block[..2].copy_from_slice(&endpoint.to_le_bytes());
            texs.push(crate::ir::Texture {
                name: Some(name.clone()), width: 4, height: 4, mip_count: 1,
                dxgi_format: 72, depth: 1, dimension: 2, mips: vec![block].into(),
                key64: Some(key), name_hash: Some(hash), extras: Dict::new(),
            });
            keys.push((name.clone(), key));
            return Some((name, key, hash));
        }
        None
    };
    let paint_swatch = primary.and_then(&mut bake);
    let secondary_swatch = if o.secondary_color.is_some() {
        None // Respect an explicit --secondary-color.
    } else if secondary_paint.is_some() && secondary_paint == picked.or(authored) && paint_swatch.is_some() {
        paint_swatch.clone()
    } else {
        secondary_paint.and_then(bake)
    };
    let secondary = o.secondary_color;
    let wheels = crate::convert::wheels::extract_wheels(&g5.fragment)?;
    let sockets: Option<Value> = fit_sockets(&mut g5, yft, o)?.filter(|s| !s.is_empty()).map(|s| {
        let repr = s.iter().map(|(k, v)| format!("'{k}': '{v}'")).collect::<Vec<_>>().join(", ");
        report.add("approximation", "weapons", format!("Pilot sockets mapped to Lazer axes: {{{repr}}}"));
        let mut d = Dict::new();
        for (k, v) in &s {
            d.set(k.as_str(), v.as_str());
        }
        Value::Dict(d)
    });
    let lowercase_keys: std::collections::HashSet<String> = keys.iter().map(|(k, _)| k.to_lowercase()).collect();
    for tx in &texs {
        assets.entry(tx.name.clone().unwrap_or_else(|| "None".into()).to_lowercase()).or_insert_with(|| tx.clone());
    }
    let bike_livery_colour = authored.filter(|_| bike);
    let mut paint_layers = std::collections::HashMap::new();
    if primary.is_some() && o.name.is_some() {
        paint_layers = crate::materials::mapping::paint_layers(&g5.fragment.drawable, &assets);
        let removed = crate::convert::extras::resolve_paint_overlap(&mut g5.fragment.drawable, &paint_layers);
        if bike {
            let badges = crate::convert::extras::restore_fairing_badges(&mut g5.fragment.drawable, &assets, &paint_layers);
            if badges > 0 {
                report.add("approximation", "materials", format!("Restored {badges} fairing badges from decal_logo"));
            }
        }
        if removed > 0 {
            report.add("approximation", "geometry", format!("Omitted {removed} duplicate faces under painted panels"));
        }
    }
    if primary.is_some() {
        paint_layers.extend(local.liveries);
    }
    let mut expected = vec![];
    let mut patches = vec![];
    if o.plate.is_some() {
        let slots = o.lods.clone().unwrap_or_else(|| (0..g5.fragment.drawable.lods.len()).collect());
        let faces = super::plates::select(&mut g5.fragment.drawable, &slots)?;
        for &slot in &slots {
            let selected = &faces[slot];
            patches.push(Value::List(selected.iter().map(|f| {
                let mut row = Dict::new();
                row.set("center",Value::List(f.center.iter().copied().map(Value::Float).collect()));
                row.set("triangles",f.triangles);
                Value::Dict(row)
            }).collect()));
            expected.push(selected.iter().map(|p| p.triangles).sum::<usize>());
            report.add("info", "plates", format!("Source LOD {slot}: {} printable patches, {} triangles", selected.len(), expected.last().unwrap()));
        }
    }
    let mut popts = PrepareOptions {
        plate: o.plate.clone(),
        motorcycle: bike,
        rider: o.rider,
        matte_trim: local.matte,
        front_entries: if o.derived_bones == "native" && !boat && !aircraft {
            crate::convert::entry::front_entries(folder, &model)
        } else {
            Default::default()
        },
        group_draw_buckets: o.group_draw_buckets,
        door_hinges: o.door_hinges,
        no_panel_bounds: o.no_panel_bounds,
        lods: o.lods.clone(),
        lod_distances: o.lod_distances.clone(),
        prune_shaders: o.prune_shaders.unwrap_or(o.lods.is_some()),
        lowest_detail: o.level.as_deref() == Some(""),
        available_textures: Some(lowercase_keys),
        secondary_color: secondary,
        texture_assets: Some(assets),
        primary_color: primary,
        picked_paint: picked.is_some(),
        // The factory pearl belongs to the factory colour.
        factory,
        pearl: factory.pearl,
        dashboard: factory.dashboard.or_else(|| crate::preview_style::dashboard_paint(folder, &model)),
        secondary_trim: secondary_paint,
        bike_livery_colour,
        material_overrides: o.material_overrides.clone(),
        paint_layers,
        paint_swatch,
        secondary_swatch,
        finish_namespace: o.name.clone().filter(|_| o.textures == "embedded"),
        preserve_skin: boat || fixed_wing,
        alpha_badges: boat || fixed_wing,
        livery_bindings: local.bindings,
        livery: o.livery.clone(),
        native_livery: o.native_livery,
        livery_paintable: o.livery_paintable,
        livery_bg: o.livery_bg.or_else(|| {
            g5.fragment.drawable.extras.get("kit_livery")?;
            authored
        }),
        extra_shader_records,
        ..rig_options(yft, o)
    };
    let mut frag = crate::gta6::from_v::prepare_level(&g5.fragment, &g5.rsc, &mut report, &popts, &mut levels.rig)?;
    drop(g5.rsc);
    for tx in std::mem::take(&mut frag.drawable.embedded_textures) {
        let name = tx.name.clone().ok_or("Unnamed generated finish")?;
        keys.push((name.clone(), tx.key64.ok_or("Missing finish texture key")?));
        if let Some(assets) = &mut popts.texture_assets {
            assets.insert(name, tx.clone());
        }
        texs.push(tx);
    }
    if suffix == "_mid" {
        // Nothing arrives if the _hi level failed or its body does not fit here.
        let high = levels.high.take().and_then(|high| high.recv().ok());
        if high.is_none() {
            levels.near = None;
        }
        if let Some((high, high_textures)) = high {
            let count = texs.len();
            if fill_near_slot(&mut frag, &mut texs, high, high_textures) {
                for tx in &texs[count..] {
                    let name = tx.name.clone().ok_or("Unnamed high-detail texture")?;
                    keys.push((name.clone(), tx.key64.ok_or("Missing high-detail texture key")?));
                    if let Some(assets) = &mut popts.texture_assets {
                        assets.insert(name.to_lowercase(), tx.clone());
                    }
                }
            } else {
                levels.near = None;
                report.add("info", "levels", "No compatible higher-detail body for the near middle slot");
            }
        }
    }
    // Before the step below, which leaves the pictures of windows alone. Lamps with the same picture need it.
    for tx in crate::textures::glass_picture::convert_glass_pictures(
        &mut frag.drawable.shaders, &texs, o.name.as_deref().unwrap_or(&model), &mut report)? {
        let name = tx.name.clone().ok_or("Unnamed glass picture")?;
        keys.push((name.clone(), tx.key64.ok_or("Missing glass picture key")?));
        if let Some(assets) = &mut popts.texture_assets {
            assets.insert(name, tx.clone());
        }
        texs.push(tx);
    }
    // Colour-slot textures must be sRGB like the native VI diffuse/emissive maps.
    let relabelled = crate::textures::embedded::resolve_material_colours(
        &frag.drawable.shaders, &mut texs, &mut report);
    if let Some(assets) = &mut popts.texture_assets {
        for name in &relabelled {
            let Some(tx) = texs.iter().find(|t| {
                t.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(name))
            }) else { continue };
            let keys: Vec<String> = assets.keys()
                .filter(|k| k.eq_ignore_ascii_case(name)).cloned().collect();
            if keys.is_empty() {
                assets.insert(name.clone(), tx.clone());
            } else {
                for k in keys {
                    assets.insert(k, tx.clone());
                }
            }
        }
    }
    t_.push(("translate".into(), t.elapsed().as_secs_f64()));
    let mut external: Vec<(String, String)> = vec![];
    if let Some(name) = &o.name {
        let lvl = format!("{name}{resource_suffix}");
        frag.name = Some(lvl.clone());
        frag.drawable.name = Some(format!("{lvl}.#ft"));
        report.add("info", "metadata", format!("resource named {lvl} (add-on model {name})"));
        external = rename_texture_refs(&mut frag, &keys, &mut report);
    }
    // The stock cars add up two detail levels, except in their finest file.
    let glowing = crate::convert::lamps::glow_areas(&frag.drawable, if suffix == "_hi" { 1 } else { 2 }, &texs);
    let mut glowing_lamps = vec![];
    if let Some(skeleton) = &mut frag.drawable.skeleton {
        glowing_lamps.extend(glowing.iter().map(|g| Value::Str(skeleton.bones[g.0].name.to_ascii_lowercase())));
        let row = |(bone, area): (usize, f32)| Value::List(vec![Value::Int(bone as i128), Value::Float(area as f64)]);
        skeleton.extras.set("lamp_areas", Value::List(glowing.into_iter().map(row).collect()));
    }
    // Finish the source-dependent measurements before allocating the output graph.
    let mut lamp_stats = Dict::new();
    if suffix == "_hi" {
        let lamps = frag.drawable.skeleton.as_ref()
            .map(|rig| crate::skeleton::derive::lamp_positions(&g5.fragment.drawable, rig))
            .transpose()?.unwrap_or_default();
        if frag.drawable.skeleton.is_some() {
            lamp_stats.set("lamp_strips", crate::skeleton::derive::lamp_strips(&g5.fragment.drawable, &lamps)?);
        }
        lamp_stats.set("lamp_positions", lamps);
        if popts.front_entries != crate::convert::entry::FrontEntries::Standard && levels.rig.as_ref().is_some_and(crate::convert::entry::driver_on_right) {
            lamp_stats.set("right_hand_drive", Value::Bool(true));
        }
    }
    let lods_v: Vec<Value> = match &o.lods {
        Some(l) => l.iter().enumerate().map(|(i, &k)| slot_dict(i, k)).collect(),
        None => g5.fragment.drawable.lods.iter().enumerate().filter(|(_, l)| l.is_some()).map(|(i, _)| slot_dict(i, i)).collect(),
    };
    drop(g5.fragment);
    let material_audit = popts.texture_assets.as_ref().map(|assets| crate::materials::audit::inspect(&frag.drawable, assets));
    drop(popts);
    if let Some(send) = levels.send_high.take() {
        // Bikes can display the first middle slot at close range too. Use
        // their detailed body without enabling car-only physics recovery.
        if o.recover_physics || bike {
            // The _mid level has already failed if it does not wait for this. Its own error is the one to report.
            let _ = send.send((frag.clone(), texs.clone()));
        }
    }

    let t = Instant::now();
    let mut syn = crate::gta6::synth::synthesize(&frag, &mut report)?;
    let embedded = crate::textures::embed::embed_textures(&mut syn.graph, &texs, true, Some(&mut report), &binding)?;
    if let Some(plate) = &o.plate {
        let mut used = std::collections::HashSet::new();
        for (slot, &count) in expected.iter().enumerate() {
            let mut triangles = 0;
            for g in frag.drawable.lods.get(slot).and_then(Option::as_ref).into_iter()
                .flat_map(|l| &l.models).flat_map(|m| &m.geometries) {
                let shader = &frag.drawable.shaders[g.shader_index as usize];
                let Some(mat) = shader.material.as_ref() else { continue };
                let Some(i) = mat.schema.param("DiffuseTex").ok().and_then(|p| p.slot) else {continue};
                if mat.textures[i as usize].as_ref().and_then(|v|v.get("source_texture")).and_then(|v|v.as_str()) == plate.name.as_deref() {
                    used.insert(g.shader_index);
                    triangles += g.indices.size() / 3;
                }
            }
            if triangles != count {
                return Err(format!("Plate coverage mismatch in {suffix} slot {slot}: {triangles} of {count} triangles"));
            }
        }
        let binding = embedded.entries.iter().find(|e|Some(e.key64)==plate.key64);
        if binding.map_or(0,|e| e.references) < used.len() || binding.is_some() == used.is_empty() {
            return Err(format!("Invalid embedded plate binding in {suffix}"));
        }
    }
    let embed_rep = embedded.as_dict();
    let mut resource = R::encode(&mut syn, &o.order)?;
    t_.push(("synthesize_write".into(), t.elapsed().as_secs_f64()));
    let t = Instant::now();
    let (inflated_cpu, inflated_gpu) = resource.sizes()?;
    t_.push(("container".into(), t.elapsed().as_secs_f64()));
    let mut stats = syn.stats;
    drop(syn.graph);
    for (key, value) in lamp_stats.0 {
        stats.set(key, value);
    }
    stats.set("glowing_lamps", Value::List(glowing_lamps));
    stats.set("collision_audit", frag.extras.get("collision_audit").cloned().unwrap_or(Value::None));
    if let Some(audit) = material_audit {
        stats.set("material_audit", audit);
    }
    if o.plate.is_some() {
        stats.set("plate_patches",Value::List(patches));
        stats.set("plate_triangles", Value::List(expected.iter().map(|&n| Value::Int(n as i128)).collect()));
        stats.set("plate_mounts", Value::List(o.plate_mounts.0.iter().map(|n|n.clone().map(Value::Str).unwrap_or(Value::None)).collect()));
    }
    stats.set("level", suffix.as_str());
    stats.set("source", basename(yft));
    stats.set("lods", Value::List(lods_v));
    stats.set(
        "lod_distances",
        Value::List(frag.drawable.lods.iter().flatten().map(|l| Value::Float(l.distance)).collect()),
    );
    stats.set("approximation", o.approximation.clone());
    stats.set("wheels", wheels);
    stats.set("derived_bones", frag.extras.get("derived_bones").cloned().unwrap_or(Value::None));
    if let Some(name) = &o.name {
        stats.set("model_name", name.as_str());
        stats.set("resource_name", format!("{name}{resource_suffix}"));
        let mut ext = Dict::new();
        for (k, v) in &external {
            ext.set(k.as_str(), v.as_str());
        }
        stats.set("external_textures", Value::Dict(ext));
        stats.set("texture_mode", o.textures.as_str());
        stats.set("embedded_textures", embed_rep);
        stats.set("texture_binding", binding.as_str());
    }
    if let Some(s) = sockets {
        stats.set("pilot_sockets", s);
    }
    let mut validation = None;
    if o.validate {
        let t = Instant::now();
        let mut ks = crate::validate::keys::default_keyset(crate::paths::root()).unwrap_or_default();
        ks.extend(keys.iter().map(|(_, v)| *v));
        let reg = crate::validate::registry::load();
        validation = Some(resource.validate(&ks, reg.as_ref())?);
        t_.push(("validate".into(), t.elapsed().as_secs_f64()));
    }
    let total: f64 = t_.iter().map(|(_, v)| v).sum();
    t_.push(("total".into(), total));
    Ok(ConversionResult {
        inflated_cpu,
        inflated_gpu,
        resource,
        texture_keys: keys,
        report,
        timings: t_,
        validation,
        stats,
    })
}

fn slot_dict(i: usize, k: usize) -> Value {
    let mut d = Dict::new();
    d.set("vi_slot", i);
    d.set("gta5_lod", k);
    Value::Dict(d)
}

// A plate assembly can include a surround and lamps using ordinary body
// shaders. Only discard it when every vertex is rigidly attached to a plate.
fn plate_only(g: &crate::ir::Geometry, bones: &[crate::ir::Bone]) -> bool {
    let plate = |id: i64| {
        bones.get(id as usize).is_some_and(|b| {
            b.name.eq_ignore_ascii_case("plate") || b.name.eq_ignore_ascii_case("platelight")
        })
    };
    if g.bone_palette.as_ref().is_some_and(|p| !p.is_empty() && !p.iter().copied().any(plate)) {
        return false;
    }
    super::extras::owners(g).is_some_and(|ids| !ids.is_empty() && ids.into_iter().all(plate))
}

#[test]
fn plate_proxy_requires_exclusive_rigid_ownership() {
    use crate::{ir::{Bone, Geometry}, value::NdArray};
    let bones = ["chassis", "plate"].map(|name| Bone { name: name.into(), ..Default::default() });
    let mut g = Geometry { bone_palette: Some(vec![1, 0]), ..Default::default() };
    g.vertices.positions = NdArray::from_f32(vec![2, 3], &[0.; 6]);
    g.vertices.blend_indices = Some(NdArray::from_u8(vec![2, 1], &[0, 0]));
    assert!(!plate_only(&g, &bones));
    g.vertices.blend_weights = Some(NdArray::from_u8(vec![2, 1], &[255, 255]));
    assert!(plate_only(&g, &bones));
    g.vertices.blend_indices = Some(NdArray::from_u8(vec![2, 1], &[0, 1]));
    assert!(!plate_only(&g, &bones));
}

/// Ignore empty slots and trailing distant-light or plate proxies.
pub fn present_lods(yft: &str) -> Result<Vec<usize>, String> {
    let g5 = crate::gta5::read_yft(yft).map_err(|e| format!("{e:?}"))?;
    Ok(populated_slots(&g5.fragment.drawable))
}

fn populated_slots(d: &crate::ir::Drawable) -> Vec<usize> {
    let bones = d.skeleton.as_ref().map_or(&[][..], |s| s.bones.as_slice());
    let mut slots: Vec<usize> = (0..d.lods.len()).filter(|&i| {
        d.lods[i].as_ref().is_some_and(|lod| {
            lod.models.iter().flat_map(|m| &m.geometries).any(|g| !empty_batch(g))
        })
    }).collect();
    while slots.len() > 1 {
        let last = d.lods[*slots.last().unwrap()].as_ref().unwrap();
        if last.models.iter().flat_map(|m| &m.geometries).any(|g| {
            !empty_batch(g) && d.shaders.get(g.shader_index as usize).and_then(|s| s.name.as_deref())
                != Some("vehicle_lightsemissive") && !plate_only(g, bones)
        }) {
            break;
        }
        slots.pop();
    }
    slots
}

/// Convert GTA V body files into every GTA VI detail-level resource ('_hi', '_mid', '').
pub fn convert_levels(
    sources: &[String],
    ytds: &[String],
    keep_unmapped_lods: bool,
    base: &ConvertOptions,
) -> Result<Vec<(String, ConversionResult, LevelSpec)>, String> {
    let bodies = BodySources::new(sources);
    let plan = body_plan(sources, keep_unmapped_lods, &bodies)?;
    convert_levels_for(plan, ytds, base, bodies, LodMap::DISTINCT)
}

fn body_plan(sources: &[String], keep: bool, bodies: &BodySources) -> Result<Vec<LevelSpec>, String> {
    plan_levels(sources, keep, &mut |p| Ok(populated_slots(&bodies.fragment(p)?.drawable)))
}

fn convert_levels_for<R: LevelOutput>(
    plan: Vec<LevelSpec>, ytds: &[String], base: &ConvertOptions, bodies: BodySources, mapping: LodMap,
) -> Result<Vec<(String, ConversionResult<R>, LevelSpec)>, String> {
    let mut out = vec![];
    // plan_levels emits the highest-detail body first. Scope its joint
    // layout to this vehicle, even when the other levels use different YFTs.
    let mut files: Vec<&str> = vec![];
    for sp in &plan {
        if !files.contains(&sp.source.as_str()) {
            files.push(&sp.source);
        }
    }
    let shared_textures = crate::textures::embedded::SharedTextures::default();
    // Multi-file imports derive their joints before adding body shells. Keep
    // that ordering when only one physical level survives, using its rig once.
    let (shared_rig, plate_mounts) = if bodies.multiple_sources() || base.plate.is_some() {
        let (rig, mounts) = std::thread::scope(|scope| {
            // The joints do not depend on the textures. The levels report what goes wrong here.
            let textures = scope.spawn(|| {
                let _ = shared_textures.load(ytds, base.name.as_deref());
            });
            let rig = share_rig(&files, &bodies, base, &plan);
            let _ = textures.join();
            rig
        })?;
        (Some(rig), mounts)
    } else { (None, Default::default()) };
    let mut levels = BodyLevels::default();
    let mod_cache = (!base.mods.is_empty()).then(|| std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())));
    let high = &plan[0];
    if plan.iter().any(|mid| blend_middle(high, mid, base)) {
        levels.near = Some((high.source.clone(), high.lods[0]));
    }
    let run_one = |(mut sp, body): (LevelSpec, Body), levels: &mut BodyLevels| -> Result<(String, ConversionResult<R>, LevelSpec), String> {
        let o = ConvertOptions {
            shared_rig: shared_rig.clone(),
            shared_textures: Some(shared_textures.clone()),
            plate_mounts: plate_mounts.clone(),
            mod_cache: mod_cache.clone(),
            level: Some(sp.level.clone()),
            lods: Some(sp.lods.clone()),
            lod_distances: Some(sp.distances.clone()),
            approximation: sp.approximation.clone(),
            ..base.clone()
        };
        // The logical high pass can supply the unsuffixed streaming resource.
        let output = if sp.level == "_hi" { mapping.slots()[0] } else { &sp.level };
        let mut res = convert_level(&sp.source, body, ytds, &o, levels, Some(output))?;
        if sp.level == "_mid" {
            if let Some((path, slot)) = &levels.near {
                sp.lods[0] = *slot;
                sp.notes.clear();
                sp.approximation = Some(format!("Near slot from {}, far slot from {}", basename(path), basename(&sp.source)));
                let mut first = slot_dict(0, *slot);
                first.as_dict_mut().unwrap().set("source", basename(path));
                res.stats.set("lods", Value::List(vec![first, slot_dict(1, sp.lods[1])]));
                res.stats.set("approximation", sp.approximation.clone());
                res.report.add("approximation", "levels", sp.approximation.as_deref().unwrap());
            }
        }
        for n in &sp.notes {
            res.report.add("info", "levels", n.clone());
        }
        res.stats.set("level_plan", sp.as_dict());
        Ok((output.to_owned(), res, sp))
    };

    let mut plan_iter = bodies.into_jobs(plan)?.into_iter();
    // Without shared joints, the other levels follow the joints of the first one.
    if shared_rig.is_none() {
        if let Some(first) = plan_iter.next() {
            out.push(run_one(first, &mut levels)?);
        }
    }
    let remaining: Vec<_> = plan_iter.collect();
    let (mut send_high, mut high) = levels.near.is_some().then(channel).unzip();
    if !remaining.is_empty() {
        let results: Vec<Result<(String, ConversionResult<R>, LevelSpec), String>> = std::thread::scope(|scope| {
            let handles: Vec<_> = remaining
                .into_iter()
                .map(|job| {
                    let mut local_levels = BodyLevels { rig: levels.rig.clone(), ..Default::default() };
                    // Only the middle level consumes the detailed near mesh and its textures.
                    match job.0.level.as_str() {
                        "_hi" => local_levels.send_high = send_high.take(),
                        "_mid" => {
                            local_levels.near = levels.near.take();
                            local_levels.high = high.take();
                        }
                        _ => {}
                    }
                    let run = &run_one;
                    scope.spawn(move || run(job, &mut local_levels))
                })
                .collect();
            // The middle level must not wait for a level that does not exist.
            drop(send_high);
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err("Level conversion thread panicked".into())))
                .collect()
        });
        for item in results {
            out.push(item?);
        }
    }
    Ok(out)
}

fn counter<'a>(items: impl Iterator<Item = &'a str>) -> Dict {
    let mut d = Dict::new();
    for k in items {
        let n = d.get(k).and_then(|v| v.as_int()).unwrap_or(0);
        d.set(k, Value::Int(n + 1));
    }
    d
}

/// `summary(res)`
pub fn summary(res: &ConversionResult) -> Dict {
    let mut d = Dict::new();
    d.set("resource_bytes", res.resource.len());
    d.set("cpu", res.inflated_cpu);
    d.set("gpu", res.inflated_gpu);
    d.set("texture_pack_bytes", 0i64);
    d.set("textures", res.texture_keys.len());
    d.set("report", Value::Dict(counter(res.report.items.iter().map(|i| i.severity.as_str()))));
    let v = res.validation.as_ref().map(|v| v.to_value());
    let issues: Vec<Value> = v
        .as_ref()
        .and_then(|v| v.get("issues"))
        .and_then(|i| i.as_seq())
        .map(|s| s.iter().filter(|i| i.get("severity").and_then(|x| x.as_str()) == Some("error")).cloned().collect())
        .unwrap_or_default();
    d.set("validation_status", v.as_ref().and_then(|v| v.get("status")).cloned().unwrap_or(Value::None));
    d.set("validation_errors", issues.len());
    d.set(
        "validation_error_codes",
        Value::Dict(counter(issues.iter().map(|i| i.get("code").and_then(|c| c.as_str()).unwrap_or("None")))),
    );
    let mut t = Dict::new();
    for (k, x) in &res.timings {
        t.set(k.as_str(), Value::Float((x * 1000.0).round() / 1000.0));
    }
    d.set("timings_s", Value::Dict(t));
    d
}

/// Write <base>.#ft and <base>.report.json.
pub fn write_result(out_dir: &str, base: &str, res: &ConversionResult) -> Result<(), String> {
    std::fs::create_dir_all(out_dir).map_err(|e| format!("{out_dir}: {e}"))?;
    let path = Path::new(out_dir).join(format!("{base}.#ft"));
    std::fs::write(&path, &res.resource).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut d = Dict::new();
    d.set("summary", Value::Dict(summary(res)));
    let text = result_report(res, d);
    let path = Path::new(out_dir).join(format!("{base}.report.json"));
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
}

fn result_report<R>(res: &ConversionResult<R>, mut d: Dict) -> String {
    let st = &res.stats;
    let g = |k: &str| st.get(k).cloned().unwrap_or(Value::None);
    d.set(
        "report",
        Value::List(
            res.report
                .items
                .iter()
                .map(|i| {
                    let mut x = Dict::new();
                    x.set("severity", i.severity.as_str());
                    x.set("subsystem", i.subsystem.as_str());
                    x.set("message", i.message.as_str());
                    Value::Dict(x)
                })
                .collect(),
        ),
    );
    let mut tk = Dict::new();
    for (k, v) in &res.texture_keys {
        tk.set(k.as_str(), format!("{v:016X}"));
    }
    d.set("texture_keys", Value::Dict(tk));
    for k in ["plate_triangles", "plate_mounts", "plate_patches"] {
        if st.get(k).is_some() { d.set(k, g(k)); }
    }
    d.set("material_audit", g("material_audit"));
    d.set("collision_audit", g("collision_audit"));
    for k in ["model_name", "resource_name"] {
        d.set(k, g(k));
    }
    d.set("external_textures", st.get("external_textures").cloned().unwrap_or(Value::Dict(Dict::new())));
    for k in ["level", "source", "lods", "lod_distances", "level_plan", "approximation"] {
        d.set(k, g(k));
    }
    d.set("texture_mode", st.get("texture_mode").cloned().unwrap_or("pack".into()));
    d.set("embedded_textures", g("embedded_textures"));
    d.set("texture_binding", st.get("texture_binding").cloned().unwrap_or("reference".into()));
    d.set("derived_bones", g("derived_bones"));
    d.set("pilot_sockets", g("pilot_sockets"));
    d.set("right_hand_drive", g("right_hand_drive"));
    d.set("lamp_positions", g("lamp_positions"));
    d.set("lamp_strips", g("lamp_strips"));
    d.set("glowing_lamps", g("glowing_lamps"));
    if let Some(Value::Dict(w)) = st.get("wheels") {
        for (k, v) in w.iter() {
            d.set(k.clone(), v.clone());
        }
    }
    d.set("validation", res.validation.as_ref().map(|v| v.to_value()).unwrap_or(Value::None));
    crate::pyjson::dumps(&Value::Dict(d), Some(1))
}

// Some exporters leave unused material slots as empty batches. Keep malformed
// meshes and wholly empty models visible to the encoder's normal error checks.
fn empty_batch(g: &crate::ir::Geometry) -> bool {
    use crate::value::DType;
    let v = &g.vertices;
    let p = &v.positions;
    if p.shape.first() == Some(&0) && g.indices.shape == [0, 3] {
        return true;
    }
    // Some exporters write placeholder faces at a single point. They cannot
    // acquire area even in motion if all vertices have identical skinning.
    // Compare exact rows so a tiny real surface is never mistaken for one.
    let count = p.len();
    let identical_rows = |a: &crate::value::NdArray| {
        let [rows, cols] = a.shape.as_slice() else { return false };
        let width = cols * a.dtype.size();
        *rows == count && width != 0 && a.data.len() == count * width
            && a.data.chunks_exact(width).all(|row| row == &a.data[..width])
    };
    count >= 3 && p.shape == [count, 3] && identical_rows(p)
        && (0..3).all(|k| p.get_f64(k).is_finite())
        && matches!(g.indices.shape.as_slice(), [n, 3] if *n > 0)
        && matches!(g.indices.dtype, DType::U16 | DType::U32)
        && g.indices.data.len() == g.indices.size() * g.indices.dtype.size()
        && (0..g.indices.size()).all(|i| g.indices.get_int(i) < count as i128)
        && match (&v.blend_indices, &v.blend_weights) {
            (None, None) => true,
            (Some(bones), Some(weights)) => {
                bones.shape == weights.shape && identical_rows(bones) && identical_rows(weights)
            }
            _ => false,
        }
}

fn omit_empty_batches(geos: &mut Vec<crate::ir::Geometry>) -> usize {
    let before = geos.len();
    if geos.iter().any(|g| !empty_batch(g)) {
        geos.retain(|g| !empty_batch(g));
    }
    before - geos.len()
}

#[test]
fn skip_only_point_batches_that_cannot_open_under_skinning() {
    use crate::value::NdArray;
    let mut point = crate::ir::Geometry::default();
    point.vertices.positions = NdArray::from_f32(vec![4, 3], &[0.4, 0.2, -0.1].repeat(4));
    point.vertices.blend_indices = Some(NdArray::from_u8(vec![4, 4], &[0, 0, 48, 0].repeat(4)));
    point.vertices.blend_weights = Some(NdArray::from_u8(vec![4, 4], &[0, 0, 255, 0].repeat(4)));
    point.indices = NdArray::from_u32(vec![8, 3], &[2, 1, 0, 3, 1, 2].repeat(4));
    assert!(empty_batch(&point));
    assert_eq!(omit_empty_batches(&mut vec![point.clone()]), 0);

    let mut tiny = point.clone();
    let mut positions = tiny.vertices.positions.to_f32();
    positions[0] += f32::EPSILON;
    positions[4] += f32::EPSILON;
    tiny.vertices.positions = NdArray::from_f32(vec![4, 3], &positions);
    let mut moving = point.clone();
    moving.vertices.blend_indices.as_mut().unwrap().data[2] = 49;
    let mut malformed = point.clone();
    malformed.indices.data[0] = 4;
    let mut batch = vec![tiny.clone(), point, moving, malformed];
    assert_eq!(omit_empty_batches(&mut batch), 1);
    assert_eq!(batch[0].vertices.positions, tiny.vertices.positions);
    assert_eq!(batch[1].vertices.blend_indices.as_ref().unwrap().data[2], 49);
    assert_eq!(batch[2].indices.get_int(0), 4);
}

#[test]
fn empty_material_slot_does_not_discard_neighboring_meshes() {
    let mut slot = crate::ir::Geometry::default();
    slot.vertices.positions.shape = vec![0, 3];
    slot.indices.shape = vec![0, 3];
    let mut mesh = slot.clone();
    mesh.vertices.positions.shape[0] = 3;
    mesh.indices.shape[0] = 1;
    mesh.shader_index = 7;
    let mut malformed = mesh.clone();
    malformed.indices.shape[0] = 0;
    let mut geos = vec![slot.clone(), mesh, malformed];
    assert_eq!(omit_empty_batches(&mut geos), 1);
    assert_eq!(geos[0].shader_index, 7);
    assert_eq!(geos[1].indices.shape, [0, 3]);
    assert_eq!(omit_empty_batches(&mut vec![slot]), 0);
}

/// `cmd_convert`
pub fn cmd_convert(a: &ConvertArgs) -> i32 {
    match convert_command(a) {
        Ok(rc) => rc,
        Err(e) => {
            eprintln!("rageconv: error: {e}");
            1
        }
    }
}

/// Preserve conversion errors for Workshop while the CLI translates them to exit codes.
pub fn convert_command(a: &ConvertArgs) -> Result<i32, String> {
    convert_with_movers(a, vec![])
}

pub fn convert_with_movers(a: &ConvertArgs, window_movers: Vec<crate::gta6::window_collision::WindowMover>) -> Result<i32, String> {
    run_command(a, command_options(a, window_movers))
}

fn command_options(a: &ConvertArgs, window_movers: Vec<crate::gta6::window_collision::WindowMover>) -> ConvertOptions {
    ConvertOptions {
        driver_seat: a.driver_seat,
        rider: a.rider,
        popup_door: a.popup_door,
        popup_pods: a.popup_pods.clone(),
        emergency: a.emergency.clone(),
        group_draw_buckets: a.group_draw_buckets,
        recover_physics: a.recover_physics,
        door_hinges: a.door_hinges,
        no_panel_bounds: a.no_panel_bounds,
        window_movers,
        cabin_light: a.cabin_light,
        tyres: a.tyres,
        brake_inset: a.brake_inset,
        plate: a.plate.clone(),
        paint: a.paint,
        high_beams: a.high_beams,
        beams: a.beams,
        aircraft_entries: a.aircraft_entries,
        name: a.name.clone(),
        textures: a.textures.clone(),
        texture_binding: a.texture_binding.clone(),
        derived_bones: a.derived_bones.clone(),
        secondary_color: a.secondary_color,
        mods: a.mods.clone(),
        livery: a.livery.clone(),
        native_livery: a.native_livery,
        livery_paintable: a.livery_paintable,
        livery_bg: a.livery_bg,
        hidden_extras: a.hidden_extras.clone(),
        shells: a.shells.iter().map(PathBuf::from).collect(),
        light_overrides: a.light_overrides.clone(),
        material_overrides: a.material_overrides.clone(),
        ..Default::default()
    }
}

pub struct WorkshopLevel {
    pub cpu: Vec<u8>,
    pub gpu: Vec<u8>,
    pub report: serde_json::Value,
}

/// Produce validated, loose body data for the workshop. No .#ft or report files.
pub fn workshop_levels(
    a: &ConvertArgs, movers: Vec<crate::gta6::window_collision::WindowMover>, models: BodySources,
) -> Result<(LodMap, BTreeMap<String, WorkshopLevel>), String> {
    let opts = command_options(a, movers);
    let mut plan = body_plan(&a.sources, a.keep_unmapped_lods, &models)?;
    let mapping = models.plan_workshop(&mut plan, &opts)?;
    let mut out = BTreeMap::new();
    let levels = convert_levels_for::<Built>(plan, &a.ytd, &opts, models, mapping)?;
    for (suffix, res, spec) in levels {
        let validation = res.validation.as_ref().ok_or("Missing vehicle validation")?;
        print_level(&format!("{}{suffix}", a.name.as_deref().unwrap_or_default()), &spec, Some(validation));
        if !validation.passed() {
            let issue = validation.issues.iter().find(|i| i.severity == "error");
            return Err(issue.map(|i| format!("{} {}", i.code, i.message))
                .unwrap_or_else(|| format!("Validation failed for {suffix}")));
        }
        // Preserve the existing report's numeric and key conversions for the package audits.
        let report = serde_json::from_str(&result_report(&res, Dict::new())).map_err(|e| e.to_string())?;
        out.insert(suffix, WorkshopLevel { cpu: res.resource.cpu, gpu: res.resource.gpu, report });
    }
    Ok((mapping, out))
}

fn print_level(name: &str, spec: &LevelSpec, validation: Option<&ValidationReport>) {
    let status = validation.map_or("None", |v| v.status.as_str());
    let lods: Vec<_> = spec.lods.iter().map(|&k| format!("{} (LOD {k})", LOD_LABEL[k])).collect();
    let note = spec.approximation.as_ref().map(|x| format!("  [APPROXIMATION: {x}]")).unwrap_or_default();
    println!("{name}: {} -> validation {status}{note}", lods.join(", "));
}

fn run_command(a: &ConvertArgs, base: ConvertOptions) -> Result<i32, String> {
    if a.levels || a.sources.len() > 1 {
        let results = convert_levels(&a.sources, &a.ytd, a.keep_unmapped_lods, &base)?;
        let mut rc = 0;
        for (lv, res, sp) in &results {
            let stem = stem_of(&sp.source);
            let b = match &a.name {
                Some(n) => format!("{n}{lv}"),
                None => format!("{}{lv}", stem.strip_suffix(level_suffix(&stem).as_str()).unwrap_or(&stem)),
            };
            write_result(&a.out, &b, res)?;
            print_level(&b, sp, res.validation.as_ref());
            if !res.validation.as_ref().map(|v| v.passed()).unwrap_or(false) {
                rc |= 1;
            }
        }
        return Ok(rc);
    }
    let res = convert(&a.sources[0], &a.ytd, &base)?;
    let b = match &a.name {
        Some(n) => format!("{n}{}", level_suffix(&a.sources[0])),
        None => stem_of(&a.sources[0]),
    };
    write_result(&a.out, &b, &res)?;
    println!("{}", crate::pyjson::dumps(&Value::Dict(summary(&res)), Some(1)));
    if let Some(n) = &a.name {
        println!("resource: {b}  (add-on model name: {n})");
    }
    Ok(if res.validation.as_ref().map(|v| v.passed()).unwrap_or(false) { 0 } else { 1 })
}
