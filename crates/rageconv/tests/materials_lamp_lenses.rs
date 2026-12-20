//! Golden tests: gta6::lamp_lenses (split_lenses, split_rear_emitters, _subset).
use rageconv::golden::{assert_same, records, CASES};
use rageconv::gta6::lamp_lenses::{_subset, split_lenses, split_rear_emitters, Variants};
use rageconv::ir::{Bone, ConversionReport, Geometry, Shader};
use rageconv::materials::registry::ShaderRegistry;
use rageconv::pyobj::{FromValue, ToValue};
use rageconv::value::{Dict, DiffOptions, Value};

fn opts() -> DiffOptions {
    DiffOptions {
        ignore: vec!["_by_hash".into(), "_by_label".into()],
        ..Default::default()
    }
}

fn variants(v: &Value) -> Variants {
    v.as_dict()
        .unwrap()
        .iter()
        .map(|(k, x)| (k.as_int().unwrap() as i64, x.as_int().unwrap() as i64))
        .collect()
}

fn variants_value(v: &Variants) -> Value {
    let mut d = Dict::new();
    for &(a, b) in v {
        d.set(Value::Int(a as i128), Value::Int(b as i128));
    }
    Value::Dict(d)
}

fn check_stage(
    name: &str,
    stage: impl Fn(
        Vec<Geometry>,
        &[Bone],
        &mut Vec<Shader>,
        &ShaderRegistry,
        &mut Variants,
        &mut ConversionReport,
    ) -> Result<Vec<Geometry>, String>,
) {
    let reg = ShaderRegistry::load().unwrap();
    let mut n = 0;
    for case in CASES {
        // split_rear_emitters receives split_lenses' output (a list iterator the tracer cannot record)
        let lens_out: Vec<Value> = records(case, "rageconv.gta6.lamp_lenses.split_lenses")
            .map(|r| r.result)
            .collect();
        for (i, r) in records(case, &format!("rageconv.gta6.lamp_lenses.{name}")).enumerate() {
            let gv = if name == "split_lenses" {
                r.args[0].clone()
            } else {
                lens_out[i].clone()
            };
            let geos = Vec::<Geometry>::from_value(&gv).unwrap();
            let bones = Vec::<Bone>::from_value(&r.args[1]).unwrap();
            let mut shaders = Vec::<Shader>::from_value(&r.args[2]).unwrap();
            let mut var = variants(&r.args[4]);
            let mut report = ConversionReport::from_value(&r.args[5]).unwrap();
            let out = stage(geos, &bones, &mut shaders, &reg, &mut var, &mut report).unwrap();
            let ctx = format!("{case} {name} #{i}");
            assert_same(&r.result, &out.to_value(), &opts(), &ctx);
            let after = r.after_args.as_ref().unwrap();
            assert_same(
                &after[2],
                &shaders.to_value(),
                &opts(),
                &format!("{ctx} shaders"),
            );
            assert_same(
                &after[4],
                &variants_value(&var),
                &opts(),
                &format!("{ctx} variants"),
            );
            assert_same(
                &after[5],
                &report.to_value(),
                &opts(),
                &format!("{ctx} report"),
            );
            n += 1;
        }
    }
    eprintln!("{name}: {n} records");
}

#[test]
fn lamp_split_lenses() {
    check_stage("split_lenses", split_lenses);
}

#[test]
fn lamp_split_rear_emitters() {
    check_stage("split_rear_emitters", split_rear_emitters);
}

#[test]
fn lamp_subset() {
    let mut n = 0;
    for case in CASES {
        for (i, r) in records(case, "rageconv.gta6.lamp_lenses._subset").enumerate() {
            let g = Geometry::from_value(&r.args[0]).unwrap();
            let m = r.args[1].as_nd().unwrap();
            let mask: Vec<bool> = (0..m.size()).map(|k| m.get_int(k) != 0).collect();
            assert_same(
                &r.result,
                &_subset(&g, &mask).to_value(),
                &opts(),
                &format!("{case} _subset #{i}"),
            );
            n += 1;
        }
    }
    eprintln!("_subset: {n} records");
}
