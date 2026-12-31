//! Port of rageconv/validate/structural.py: structural validation entry point (container + typed pointer-graph
//! walk + consistency rules).
use super::keys::default_keyset;
use super::mem::{py_round, Issue, Mem};
use super::parse::Walker;
use super::registry::{self, Registry};
use super::rsc;
use crate::value::{Dict, Value};
use std::collections::HashSet;
use std::path::Path;

/// `report["container"]`.
#[derive(Clone, Debug, PartialEq)]
pub struct ContainerSummary {
    pub prefix: bool,
    pub streams: usize,
    pub cpu_pages: usize,
    pub gpu_pages: usize,
    pub virtual_size: usize,
    pub physical_size: usize,
}

/// The dict `validate_bytes` returns. `unreadable` reports (container.unreadable) carry only file, status,
/// errors, warnings and issues, like Python.
#[derive(Clone, Debug, PartialEq)]
pub struct ValidationReport {
    pub file: String,
    pub status: String,
    pub kind: Option<String>,
    pub errors: usize,
    pub warnings: usize,
    pub container: Option<ContainerSummary>,
    /// {"V": {claimed, size, fraction}, "P": {...}} or None when the walk raised
    pub coverage: Option<Dict>,
    pub texture_keys: Vec<String>,
    pub issues: Vec<Issue>,
    pub seconds: f64,
    pub unreadable: bool,
}

impl ValidationReport {
    pub fn passed(&self) -> bool {
        self.status == "PASS"
    }

    /// The Python dict, keys in Python's order (golden encoding: floats as Value::Float).
    pub fn to_value(&self) -> Value {
        let mut d = Dict::new();
        d.set("file", self.file.as_str());
        d.set("status", self.status.as_str());
        let issues = Value::List(self.issues.iter().map(Issue::to_value).collect());
        if self.unreadable {
            d.set("errors", Value::Int(self.errors as i128));
            d.set("warnings", Value::Int(self.warnings as i128));
            d.set("issues", issues);
            return Value::Dict(d);
        }
        d.set(
            "kind",
            self.kind.clone().map(Value::Str).unwrap_or(Value::None),
        );
        d.set("errors", Value::Int(self.errors as i128));
        d.set("warnings", Value::Int(self.warnings as i128));
        let c = self.container.as_ref().expect("container summary");
        let mut cd = Dict::new();
        cd.set("prefix", c.prefix);
        cd.set("streams", Value::Int(c.streams as i128));
        cd.set("cpu_pages", Value::Int(c.cpu_pages as i128));
        cd.set("gpu_pages", Value::Int(c.gpu_pages as i128));
        cd.set("virtual", Value::Int(c.virtual_size as i128));
        cd.set("physical", Value::Int(c.physical_size as i128));
        d.set("container", Value::Dict(cd));
        d.set(
            "coverage",
            self.coverage
                .clone()
                .map(Value::Dict)
                .unwrap_or(Value::None),
        );
        d.set(
            "texture_keys",
            Value::List(
                self.texture_keys
                    .iter()
                    .map(|k| Value::Str(k.clone()))
                    .collect(),
            ),
        );
        d.set("issues", issues);
        d.set("seconds", Value::Float(self.seconds));
        Value::Dict(d)
    }

    /// Plain JSON as Python's `json.dump` would write the dict (ints, floats, strings, null).
    pub fn to_json(&self) -> serde_json::Value {
        plain_json(&self.to_value())
    }
}

/// Value -> ordinary JSON (dict order kept; floats as JSON numbers).
pub fn plain_json(v: &Value) -> serde_json::Value {
    use serde_json::Value as J;
    match v {
        Value::None => J::Null,
        Value::Bool(b) => J::Bool(*b),
        Value::Int(i) => J::from(*i as i64),
        Value::Float(f) => serde_json::Number::from_f64(*f)
            .map(J::Number)
            .unwrap_or(J::Null),
        Value::Str(s) => J::String(s.clone()),
        Value::List(a) | Value::Tuple(a) => J::Array(a.iter().map(plain_json).collect()),
        Value::Dict(d) => {
            let mut o = serde_json::Map::new();
            for (k, x) in d.iter() {
                o.insert(
                    k.as_str()
                        .map(String::from)
                        .unwrap_or_else(|| format!("{k:?}")),
                    plain_json(x),
                );
            }
            J::Object(o)
        }
        other => J::String(format!("{other:?}")),
    }
}

/// `validate_bytes(data, keyset=..., registry=..., name=...)`.
pub fn validate_bytes(
    data: &[u8],
    keyset: Option<&HashSet<u64>>,
    registry: Option<&Registry>,
    name: &str,
) -> ValidationReport {
    let t0 = std::time::Instant::now();
    let c = match rsc::read(data) {
        Ok(c) => c,
        Err(rsc::ContainerError(e)) => {
            return ValidationReport {
                file: name.into(),
                status: "FAIL".into(),
                kind: None,
                errors: 1,
                warnings: 0,
                container: None,
                coverage: None,
                texture_keys: vec![],
                issues: vec![Issue::new("error", "container.unreadable", "container", e)],
                seconds: 0.0,
                unreadable: true,
            }
        }
    };
    validate_container(c, keyset, registry, name, t0).0
}

/// Validate the page map, sizes and the typed graph without constructing a zlib stream.
pub(crate) fn validate_parts(
    cpu: &mut Vec<u8>, gpu: &mut Vec<u8>, pages: &(Vec<usize>, Vec<usize>),
    keys: &HashSet<u64>, registry: Option<&Registry>,
) -> Result<ValidationReport, String> {
    let t0 = std::time::Instant::now();
    let c = rsc::from_parts(std::mem::take(cpu), std::mem::take(gpu), pages)
        .map_err(|e| e.0)?;
    let (result, v, p) = validate_container(c, Some(keys), registry, "<pages>", t0);
    *cpu = v;
    *gpu = p;
    Ok(result)
}

fn validate_container(
    c: rsc::Container, keyset: Option<&HashSet<u64>>, registry: Option<&Registry>,
    name: &str, t0: std::time::Instant,
) -> (ValidationReport, Vec<u8>, Vec<u8>) {
    let mut issues: Vec<Issue> = c
        .issues
        .iter()
        .map(|(s, code, msg)| Issue::new(s, code, "container", msg.clone()))
        .collect();
    let summary = ContainerSummary {
        prefix: c.prefix,
        streams: c.streams.len(),
        cpu_pages: c.cpu_pages,
        gpu_pages: c.gpu_pages,
        virtual_size: c.v.len(),
        physical_size: c.p.len(),
    };
    let m = Mem::new(c.v, c.p);
    let mut w = Walker::new(m, keyset, registry);
    if let Err(e) = w.walk() {
        // a crash on malformed input is itself a finding, never a pass
        w.m.err(
            "walker.exception",
            "walker",
            format!("{}: {}", e.kind, e.msg),
        );
    }
    issues.append(&mut w.m.issues);
    let errors = issues.iter().filter(|i| i.severity == "error").count();
    let warnings = issues.iter().filter(|i| i.severity == "warn").count();
    let report = ValidationReport {
        file: name.into(),
        status: if errors != 0 { "FAIL" } else { "PASS" }.into(),
        kind: w.kind.clone(),
        errors,
        warnings,
        container: Some(summary),
        coverage: w.coverage.take(),
        texture_keys: w.texture_keys.iter().map(|k| format!("{k:016X}")).collect(),
        issues,
        seconds: py_round(t0.elapsed().as_secs_f64(), 4),
        unreadable: false,
    };
    (report, w.m.v, w.m.p)
}

/// `validate_file(path)` with the default keyset and registry.
pub fn validate_file(path: &Path) -> std::io::Result<ValidationReport> {
    let data = std::fs::read(path)?;
    let ks = default_keyset(crate::paths::root());
    let reg = registry::load();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(validate_bytes(&data, ks.as_ref(), reg.as_ref(), &name))
}
