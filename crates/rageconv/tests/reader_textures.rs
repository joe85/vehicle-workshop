//! Golden tests for textures::{embedded::prepare_textures, translate, decode} (reader area).
use rageconv::golden::{assert_same, records, CASES};
use rageconv::ir::{ConversionReport, Texture};
use rageconv::pyobj::{FromValue, ToValue};
use rageconv::textures::{decode, embedded, translate};
use rageconv::value::{DiffOptions, Value};

fn strict() -> DiffOptions {
    DiffOptions::default()
}

#[test]
fn prepare_textures_matches_python() {
    let mut n = 0;
    for case in CASES {
        for (i, r) in records(case, "rageconv.textures.embedded.prepare_textures").enumerate() {
            let paths: Vec<String> = r.args[0]
                .as_seq()
                .unwrap()
                .iter()
                .map(|p| p.as_str().unwrap().to_string())
                .collect();
            let model = r.arg(1, "model").and_then(|m| m.as_str()).map(String::from);
            let rep_in = r.arg(2, "report").cloned().unwrap_or(Value::None);
            let mut rep = if rep_in.is_none() {
                None
            } else {
                Some(ConversionReport::from_value(&rep_in).unwrap())
            };
            let out = embedded::prepare_textures(&paths, model.as_deref(), rep.as_mut()).unwrap();
            assert_same(
                &r.result,
                &out.to_value(),
                &strict(),
                &format!("{case} prepare_textures #{i}"),
            );
            if let Some(after) = &r.after_kwargs {
                if let Some(rv) = after.get("report") {
                    assert_same(
                        rv,
                        &rep.unwrap().to_value(),
                        &strict(),
                        &format!("{case} prepare_textures report #{i}"),
                    );
                }
            }
            n += 1;
        }
    }
    eprintln!("prepare_textures: {n} calls compared");
}

#[test]
fn translate_plan_apply_match_python() {
    let mut n = 0;
    for case in CASES {
        for (i, r) in records(case, "rageconv.textures.translate.plan").enumerate() {
            let t = Texture::from_value(&r.args[0]).unwrap();
            let role = r.arg(1, "role").and_then(|v| v.as_str()).map(String::from);
            let srgb = r.arg(2, "srgb").and_then(|v| v.as_bool());
            match translate::plan(&t, role.as_deref(), srgb) {
                Ok(p) => assert_same(
                    &r.result,
                    &p.to_value(),
                    &strict(),
                    &format!("{case} plan #{i}"),
                ),
                Err(e) => assert_eq!(
                    r.raises.as_deref(),
                    Some(format!("ValueError: {e}").as_str())
                ),
            }
            n += 1;
        }
        for (i, r) in records(case, "rageconv.textures.translate.apply").enumerate() {
            let t = Texture::from_value(&r.args[0]).unwrap();
            let p = translate::TexturePlan::from_value(&r.args[1]).unwrap();
            assert_same(
                &r.result,
                &translate::apply(&t, &p).to_value(),
                &strict(),
                &format!("{case} apply #{i}"),
            );
            n += 1;
        }
    }
    eprintln!("plan/apply: {n} calls compared");
}

#[test]
fn decode_rgba_matches_texture2ddecoder() {
    let mut n = 0;
    for case in ["probe", "banshee", "sleighmas", "m31"] {
        for (i, r) in records(case, "rageconv.textures.decode.decode_rgba").enumerate() {
            let data = r.args[0].as_bytes().unwrap();
            let (w, h, f) = (
                r.args[1].as_int().unwrap() as usize,
                r.args[2].as_int().unwrap() as usize,
                r.args[3].as_int().unwrap() as i64,
            );
            let out = decode::decode_rgba(data, w, h, f).unwrap();
            assert_same(
                &r.result,
                &Value::Nd(out),
                &strict(),
                &format!("{case} decode_rgba #{i} dxgi {f} {w}x{h}"),
            );
            n += 1;
        }
    }
    eprintln!("decode_rgba: {n} calls compared");
}

#[test]
fn tiling_matches_python() {
    use rageconv::textures::{formats, tiling};
    let mut n = 0;
    for (i, r) in records("probe", "rageconv.textures.tiling").enumerate() {
        let a = |k: usize| r.args[k].as_int().unwrap() as i64;
        let (dxgi, w, h) = (a(0), a(1), a(2));
        let (large, lone) = (r.args[3].as_bool().unwrap(), r.args[4].as_bool().unwrap());
        let mem = r.args[5].as_bytes().unwrap();
        let f = formats::info(dxgi).unwrap();
        let tile = tiling::tile_of(f.element_bytes, large);
        let lengths = tiling::chain_lengths(w, h, f, &tile);
        let unit = *lengths.last().unwrap();
        let levels = tiling::chain(w, h, f, &tile, lone, unit);
        let ints = |v: &[i64]| Value::List(v.iter().map(|&x| Value::Int(x as i128)).collect());
        let mips = match &levels {
            None => Value::None,
            Some(lv) => match tiling::read_chain(mem, lv, 0, &tile, 1, 0, false, 0) {
                Ok(m) => Value::List(m.into_iter().map(Value::Bytes).collect()),
                Err(e) => Value::Str(e),
            },
        };
        let mut d = rageconv::value::Dict::new();
        d.set(
            "tile",
            Value::List(vec![
                tile.pattern.into(),
                tile.width.into(),
                tile.height.into(),
                tile.element.into(),
                ints(&tile.slots),
            ]),
        );
        d.set("lengths", ints(&lengths));
        d.set(
            "unit_for_mips",
            ints(
                &(1..13)
                    .map(|m| tiling::chain_unit_for_mips(w, h, f, &tile, m))
                    .collect::<Vec<_>>(),
            ),
        );
        d.set(
            "levels",
            match &levels {
                None => Value::None,
                Some(lv) => Value::List(
                    lv.iter()
                        .map(|l| {
                            Value::List(vec![
                                l.at.into(),
                                l.ew.into(),
                                l.eh.into(),
                                l.tail.into(),
                                l.length.into(),
                            ])
                        })
                        .collect(),
                ),
            },
        );
        d.set("mips", mips.clone());
        assert_same(
            &r.result,
            &Value::Dict(d),
            &strict(),
            &format!("tiling #{i} dxgi {dxgi} {w}x{h} large {large} lone {lone}"),
        );
        // place is the inverse of untile on the same layout
        if let (Some(lv), Value::List(ms)) = (&levels, &mips) {
            let mut m2 = mem.to_vec();
            let data: Vec<Vec<u8>> = ms.iter().map(|b| b.as_bytes().unwrap().to_vec()).collect();
            tiling::write_chain(&mut m2, lv, &data, &tile, 1, 0, false, 0).unwrap();
            assert_eq!(
                tiling::read_chain(&m2, lv, 0, &tile, 1, 0, false, 0).unwrap(),
                data
            );
        }
        n += 1;
    }
    eprintln!("tiling: {n} layouts compared");
}
