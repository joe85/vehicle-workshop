//! Shared helpers for the geometry golden tests.
#![allow(dead_code)]
use rageconv::golden::{records, Record, CASES};
use rageconv::value::{DiffOptions, Value};

pub fn strict() -> DiffOptions {
    DiffOptions::default()
}

/// Run `f` on every golden record of `func` in every case; returns the number of records checked.
pub fn each(func: &str, mut f: impl FnMut(&str, usize, &Record)) -> usize {
    let mut n = 0;
    for case in CASES {
        for (i, r) in records(case, func).enumerate() {
            f(case, i, &r);
            n += 1;
        }
    }
    eprintln!("{func}: {n} records");
    n
}

pub fn int_list(v: &Value) -> Vec<i64> {
    match v {
        Value::Nd(a) => (0..a.size()).map(|i| a.get_int(i) as i64).collect(),
        _ => v
            .as_seq()
            .map(|s| s.iter().map(|x| x.as_int().unwrap() as i64).collect())
            .unwrap_or_default(),
    }
}

pub fn opt_int(v: Option<&Value>) -> Option<i64> {
    v.and_then(|x| x.as_int()).map(|x| x as i64)
}

/// A golden record that may carry "report_added" (tools/rustport/trace_geometry.py).
pub struct RRecord {
    pub args: Vec<Value>,
    pub kwargs: rageconv::value::Dict,
    pub result: Value,
    pub report_added: Vec<[String; 3]>,
}

impl RRecord {
    pub fn arg(&self, i: usize, name: &str) -> Option<&Value> {
        self.args.get(i).or_else(|| self.kwargs.get(name))
    }
}

pub fn each_reported(func: &str, mut f: impl FnMut(&str, usize, &RRecord)) -> usize {
    use std::io::BufRead;
    let mut n = 0;
    for case in CASES {
        let path = rageconv::golden::dir()
            .join(case)
            .join(format!("{func}.jsonl"));
        let Ok(file) = std::fs::File::open(&path) else {
            if std::env::var("RAGECONV_REQUIRE_GOLDEN").as_deref() == Ok("1") {
                panic!("golden file missing: {}", path.display());
            }
            eprintln!("golden: {} not found, skipping", path.display());
            continue;
        };
        for (i, line) in std::io::BufReader::with_capacity(1 << 24, file)
            .lines()
            .enumerate()
        {
            let j: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
            let mut kwargs = rageconv::value::Dict::new();
            for (k, x) in j["kwargs"].as_object().unwrap() {
                kwargs.set(k.as_str(), Value::from_json(x).unwrap());
            }
            let rec = RRecord {
                args: j["args"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| Value::from_json(x).unwrap())
                    .collect(),
                kwargs,
                result: Value::from_json(&j["result"]).unwrap(),
                report_added: j
                    .get("report_added")
                    .and_then(|r| r.as_array())
                    .map(|a| {
                        a.iter()
                            .map(|it| {
                                let s = |k: usize| it[k].as_str().unwrap().to_string();
                                [s(0), s(1), s(2)]
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            };
            f(case, i, &rec);
            n += 1;
        }
    }
    eprintln!("{func}: {n} records");
    n
}

pub fn report_items(r: &rageconv::ir::ConversionReport) -> Vec<[String; 3]> {
    r.items
        .iter()
        .map(|i| [i.severity.clone(), i.subsystem.clone(), i.message.clone()])
        .collect()
}
