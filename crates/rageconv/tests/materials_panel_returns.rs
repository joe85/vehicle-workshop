//! Golden tests: gta6::panel_returns (door_returns, dash_backs). The traced calls skip `drawable`; it is
//! recovered from the traced `rageconv.gta5.read_yft` results by matching the model geometries.
use rageconv::golden::{assert_same, records, CASES};
use rageconv::gta6::panel_returns::{dash_backs, door_returns};
use rageconv::ir::{ConversionReport, Drawable, Geometry};
use rageconv::pyobj::{FromValue, ToValue};
use rageconv::value::DiffOptions;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

fn fp(g: &Geometry) -> u64 {
    let mut h = DefaultHasher::new();
    g.indices.data.hash(&mut h);
    g.vertices.positions.data.hash(&mut h);
    h.finish()
}

/// (fingerprints of every model's geometries, drawable without lods)
fn drawables(case: &str) -> Vec<(Vec<Vec<u64>>, Drawable)> {
    records(case, "rageconv.gta5.read_yft")
        .map(|r| {
            let mut d = Drawable::from_value(r.result.at("fragment").at("drawable")).unwrap();
            let fps = d
                .lods
                .iter()
                .flatten()
                .flat_map(|l| {
                    l.models
                        .iter()
                        .map(|m| m.geometries.iter().map(fp).collect::<Vec<_>>())
                })
                .collect();
            d.lods.clear();
            (fps, d)
        })
        .collect()
}

fn check(
    name: &str,
    f: fn(&[Geometry], &Drawable, &mut ConversionReport) -> Result<Vec<Geometry>, String>,
) {
    let mut n = 0;
    for case in CASES {
        let ds = drawables(case);
        for (i, r) in records(case, &format!("rageconv.gta6.panel_returns.{name}")).enumerate() {
            let geos = Vec::<Geometry>::from_value(&r.args[0]).unwrap();
            let key: Vec<u64> = geos.iter().map(fp).collect();
            let d = &ds
                .iter()
                .find(|(fps, _)| fps.contains(&key))
                .unwrap_or_else(|| panic!("{case} {name} #{i}: drawable not found"))
                .1;
            let mut report = ConversionReport::from_value(&r.args[2]).unwrap();
            let out = f(&geos, d, &mut report).unwrap();
            let ctx = format!("{case} {name} #{i}");
            assert_same(&r.result, &out.to_value(), &DiffOptions::default(), &ctx);
            assert_same(
                &r.after_args.as_ref().unwrap()[2],
                &report.to_value(),
                &DiffOptions::default(),
                &format!("{ctx} report"),
            );
            n += 1;
        }
    }
    eprintln!("{name}: {n} records");
}

#[test]
fn panel_door_returns() {
    check("door_returns", door_returns);
}

#[test]
fn panel_dash_backs() {
    check("dash_backs", dash_backs);
}
