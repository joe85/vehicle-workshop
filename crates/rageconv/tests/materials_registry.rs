//! Golden tests: materials registry, shader-group parser, translate.
use rageconv::golden::{assert_same, records, CASES};
use rageconv::materials::database::load_names;
use rageconv::materials::mapping::translate;
use rageconv::materials::registry::ShaderRegistry;
use rageconv::materials::shadergroup::{gta5_fragment_shader_group, ShaderRecord};
use rageconv::pyobj::{FromValue, ToValue};
use rageconv::value::{DiffOptions, Value};
use std::collections::HashSet;

fn opts() -> DiffOptions {
    DiffOptions {
        ignore: vec!["_by_hash".into(), "_by_label".into()],
        ..Default::default()
    }
}

fn str_set(v: Option<&Value>) -> Option<HashSet<String>> {
    match v {
        None | Some(Value::None) => None,
        Some(v) => Some(
            v.as_seq()
                .unwrap()
                .iter()
                .map(|x| x.as_str().unwrap().to_string())
                .collect(),
        ),
    }
}

#[test]
fn registry_load() {
    let reg = ShaderRegistry::load().unwrap();
    let mut n = 0;
    for case in CASES {
        for r in records(case, "rageconv.materials.registry.ShaderRegistry.load") {
            let schemas = r.result.at("schemas").as_dict().unwrap();
            assert_eq!(schemas.len(), reg.schemas.len());
            for ((k, v), s) in schemas.iter().zip(&reg.schemas) {
                assert_eq!(k.as_int().unwrap() as i64, s.hash);
                assert_same(
                    v,
                    &s.to_value(),
                    &opts(),
                    &format!("{case} load {}", s.hash),
                );
            }
            n += 1;
        }
    }
    eprintln!("registry_load: {n} records");
}

#[test]
fn registry_instantiate() {
    let reg = ShaderRegistry::load().unwrap();
    let mut n = 0;
    for case in CASES {
        for (i, r) in records(
            case,
            "rageconv.materials.registry.ShaderRegistry.instantiate",
        )
        .enumerate()
        {
            let key = r.arg(1, "key").unwrap();
            let bucket = r
                .arg(2, "draw_bucket")
                .and_then(|b| b.as_int())
                .map(|b| b as i64);
            let m = match key {
                Value::Str(s) => reg.instantiate(s.as_str(), bucket),
                Value::Int(h) => reg.instantiate(*h as i64, bucket),
                o => panic!("key {o:?}"),
            };
            match (&r.raises, m) {
                (Some(e), Err(a)) => assert_eq!(e, &format!("RegistryError: {a}")),
                (None, Ok(m)) => assert_same(
                    &r.result,
                    &m.to_value(),
                    &opts(),
                    &format!("{case} instantiate #{i}"),
                ),
                (e, a) => panic!("{case} #{i}: expected {e:?}, got {:?}", a.map(|_| ())),
            }
            n += 1;
        }
    }
    eprintln!("registry_instantiate: {n} records");
}

#[test]
fn shader_group_gta5() {
    let mut n = 0;
    for case in CASES {
        for (i, r) in records(
            case,
            "rageconv.materials.shadergroup.gta5_fragment_shader_group",
        )
        .enumerate()
        {
            let v = r.arg(0, "virtual").unwrap().as_bytes().unwrap();
            let p = r
                .arg(1, "physical")
                .map(|p| p.as_bytes().unwrap())
                .unwrap_or(&[]);
            let g = gta5_fragment_shader_group(v, p).unwrap();
            assert_same(
                &r.result,
                &g.to_value(),
                &opts(),
                &format!("{case} shadergroup #{i}"),
            );
            n += 1;
        }
    }
    eprintln!("shader_group_gta5: {n} records");
}

#[test]
fn mapping_translate() {
    let reg = ShaderRegistry::load().unwrap();
    let names = load_names().unwrap();
    let mut n = 0;
    for case in CASES {
        for (i, r) in records(case, "rageconv.materials.mapping.translate").enumerate() {
            let rec = ShaderRecord::from_value(r.arg(0, "rec").unwrap()).unwrap();
            let lowest = r
                .arg(3, "lowest_detail")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let avail = str_set(r.arg(4, "available_textures"));
            let skins = str_set(r.kwargs.get("skins")).unwrap_or_default();
            let tank = r
                .kwargs
                .get("tank")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let badges = r
                .kwargs
                .get("alpha_badges")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let plan = translate(
                &rec,
                &names,
                &reg,
                lowest,
                avail.as_ref(),
                &skins,
                tank,
                badges,
            )
            .unwrap();
            assert_same(
                &r.result,
                &plan.to_value(),
                &opts(),
                &format!("{case} translate #{i}"),
            );
            n += 1;
        }
    }
    eprintln!("mapping_translate: {n} records");
}
