//! Golden records from `python -m tools.rustport.golden trace` (see tools/rustport/trace.py).
//!
//! Records live in `$RAGECONV_GOLDEN/<case>/<module>.<qualname>.jsonl` (default
//! `<root>/work/rustport/golden`). Tests skip quietly when a record file is absent so `cargo test` works
//! without golden data; set `RAGECONV_REQUIRE_GOLDEN=1` to make absence a failure.
use crate::value::{diff, Dict, DiffOptions, Value};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;

pub const CASES: [&str; 3] = ["banshee", "sleighmas", "m31"];

pub struct Record {
    pub args: Vec<Value>,
    pub kwargs: Dict,
    pub result: Value,
    pub after_args: Option<Vec<Value>>,
    pub after_kwargs: Option<Dict>,
    pub raises: Option<String>,
}

impl Record {
    /// Positional argument i, or the keyword `name` when it was passed by keyword.
    pub fn arg(&self, i: usize, name: &str) -> Option<&Value> {
        self.args.get(i).or_else(|| self.kwargs.get(name))
    }
}

pub fn dir() -> PathBuf {
    std::env::var("RAGECONV_GOLDEN")
        .map(PathBuf::from)
        .unwrap_or_else(|_| crate::paths::root().join("work/rustport/golden"))
}

/// All recorded calls of `func` (e.g. "rageconv.gta5.read_yft") for `case`, streamed one line at a time.
pub fn records(case: &str, func: &str) -> Box<dyn Iterator<Item = Record>> {
    let path = dir().join(case).join(format!("{func}.jsonl"));
    let file = match std::fs::File::open(&path) {
        Ok(f) => f,
        Err(_) => {
            if std::env::var("RAGECONV_REQUIRE_GOLDEN").as_deref() == Ok("1") {
                panic!("golden file missing: {}", path.display());
            }
            eprintln!("golden: {} not found, skipping", path.display());
            return Box::new(std::iter::empty());
        }
    };
    let reader = BufReader::with_capacity(1 << 24, file);
    Box::new(reader.lines().map(move |line| {
        let line = line.expect("read golden line");
        let j: serde_json::Value = serde_json::from_str(&line).expect("golden JSON");
        let seq = |v: Option<&serde_json::Value>| -> Option<Vec<Value>> {
            v.map(|a| {
                a.as_array()
                    .unwrap()
                    .iter()
                    .map(|x| Value::from_json(x).unwrap())
                    .collect()
            })
        };
        let dict = |v: Option<&serde_json::Value>| -> Option<Dict> {
            v.map(|o| {
                let mut d = Dict::new();
                for (k, x) in o.as_object().unwrap() {
                    d.set(k.as_str(), Value::from_json(x).unwrap());
                }
                d
            })
        };
        let after = j.get("after");
        Record {
            args: seq(j.get("args")).unwrap_or_default(),
            kwargs: dict(j.get("kwargs")).unwrap_or_default(),
            result: j
                .get("result")
                .map(|r| Value::from_json(r).unwrap())
                .unwrap_or(Value::None),
            after_args: after.and_then(|a| seq(a.get("args"))),
            after_kwargs: after.and_then(|a| dict(a.get("kwargs"))),
            raises: j.get("raises").and_then(|r| r.as_str()).map(String::from),
        }
    }))
}

/// Assert `actual` equals the golden `expected`, printing the first differences with `context`.
pub fn assert_same(expected: &Value, actual: &Value, opts: &DiffOptions, context: &str) {
    let d = diff(expected, actual, opts);
    if !d.is_empty() {
        panic!("{context}: {} difference(s)\n  {}", d.len(), d.join("\n  "));
    }
}
