//! synthesize -> embed_textures -> build_parts / write_resource from the golden Python inputs: the inflated
//! CPU/GPU bytes, page sizes, stats, remaps and report items must equal Python's for every level of every case.
//! `WRITER_CASES=banshee,m31` restricts the cases (m31 golden records need several GB of memory).
use rageconv::container::rsc8::Rsc8;
use rageconv::golden::{assert_same, records, CASES};
use rageconv::gta6::synth::synthesize;
use rageconv::ir::{ConversionReport, Fragment, Texture};
use rageconv::pyobj::{FromValue, ToValue};
use rageconv::textures::embed::embed_textures;
use rageconv::value::{DiffOptions, Value};

fn cases() -> Vec<String> {
    match std::env::var("WRITER_CASES") {
        Ok(s) => s.split(',').map(String::from).collect(),
        Err(_) => CASES.iter().map(|s| s.to_string()).collect(),
    }
}

fn first_diff(a: &[u8], b: &[u8]) -> Option<usize> {
    if a == b {
        return None;
    }
    Some(a.iter().zip(b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len())))
}

fn report_arg(args: &[Value], kwargs: &rageconv::value::Dict, i: usize) -> Value {
    args.get(i).or_else(|| kwargs.get("report")).cloned().unwrap_or(Value::None)
}

#[test]
fn writer_bytes_identical() {
    let opts = DiffOptions::default();
    let mut failures = vec![];
    for case in cases() {
        let synth = records(&case, "rageconv.gta6.synth.synthesize");
        let embed = records(&case, "rageconv.textures.embedded.embed_textures");
        let build = records(&case, "rageconv.gta6.writer.build_parts");
        let write = records(&case, "rageconv.gta6.writer.write_resource");
        for (lv, (((sr, er), br), wr)) in synth.zip(embed).zip(build).zip(write).enumerate() {
            let ctx = format!("{case} level#{lv}");
            // ---------------------------------------------------------------- synthesize
            let frag = Fragment::from_value(&sr.args[0]).unwrap_or_else(|e| panic!("{ctx}: frag: {e}"));
            let mut report = ConversionReport::from_value(&report_arg(&sr.args, &sr.kwargs, 1))
                .unwrap_or_else(|e| panic!("{ctx}: report: {e}"));
            let mut syn = synthesize(&frag, &mut report).unwrap_or_else(|e| panic!("{ctx}: synthesize: {e}"));
            let res = sr.result.get("f").unwrap_or(&sr.result);
            assert_same(res.at("stats"), &Value::Dict(syn.stats.clone()), &opts, &format!("{ctx} stats"));
            let remaps = Value::List(syn.remaps.iter().map(|r| r.to_value()).collect());
            assert_same(res.at("remaps"), &remaps, &opts, &format!("{ctx} remaps"));
            let after = report_arg(sr.after_args.as_deref().unwrap_or(&[]),
                                   sr.after_kwargs.as_ref().unwrap_or(&Default::default()), 1);
            assert_same(&after, &report.to_value(), &opts, &format!("{ctx} synth report"));
            drop(sr);
            // ---------------------------------------------------------------- embed_textures
            let texs: Vec<Texture> = er.args[1].as_seq().unwrap().iter()
                .map(|t| Texture::from_value(t).unwrap_or_else(|e| panic!("{ctx}: texture: {e}"))).collect();
            let binding = er.kwargs.get("binding").and_then(|b| b.as_str()).unwrap_or("reference").to_string();
            let only = er.kwargs.get("only_referenced").and_then(|b| b.as_bool()).unwrap_or(true);
            let mut erep = ConversionReport::from_value(er.kwargs.get("report").unwrap()).unwrap();
            let rep = embed_textures(&mut syn.graph, &texs, only, Some(&mut erep), &binding)
                .unwrap_or_else(|e| panic!("{ctx}: embed: {e}"));
            let gold = er.result.get("f").unwrap_or(&er.result);
            let mine = rep.as_dict();
            for k in ["joaat_fixed", "unresolved_refs", "cpu_bytes", "gpu_bytes", "binding", "object_slots",
                      "reference_slots"] {
                assert_same(gold.at(k), mine.at(k), &opts, &format!("{ctx} embed {k}"));
            }
            let gs: Vec<Vec<Value>> = gold.at("skipped").as_seq().unwrap().iter().map(|x| x.as_seq().unwrap().to_vec()).collect();
            let ms: Vec<Vec<Value>> = mine.at("skipped").as_seq().unwrap().iter().map(|x| x.as_seq().unwrap().to_vec()).collect();
            assert_same(&Value::List(gs.into_iter().map(Value::List).collect()),
                        &Value::List(ms.into_iter().map(Value::List).collect()), &opts, &format!("{ctx} embed skipped"));
            let ge = gold.at("entries").as_seq().unwrap();
            let me = mine.at("embedded").as_seq().unwrap();
            assert_eq!(ge.len(), me.len(), "{ctx}: embedded entry count");
            for (g, m) in ge.iter().zip(me) {
                let g = g.get("f").unwrap_or(g);
                for k in ["name", "dxgi", "mips", "linear_bytes", "tiled_bytes", "references", "extended_tail"] {
                    assert_same(g.at(k), m.at(k), &opts, &format!("{ctx} embed entry {k}"));
                }
                assert_eq!(format!("{:016X}", g.at("key64").as_int().unwrap()), m.at("key64").as_str().unwrap());
                assert_eq!(format!("{:08X}", g.at("joaat").as_int().unwrap()), m.at("joaat").as_str().unwrap());
            }
            let eafter = er.after_kwargs.as_ref().and_then(|k| k.get("report")).cloned().unwrap();
            assert_same(&eafter, &erep.to_value(), &opts, &format!("{ctx} embed report"));
            drop((er, texs));
            // ---------------------------------------------------------------- build_parts
            let order = br.args[1].as_str().unwrap_or("canonical").to_string();
            let built = syn.build(&order).unwrap_or_else(|e| panic!("{ctx}: build: {e}"));
            let t = br.result.as_seq().unwrap();
            let (gcpu, ggpu) = (t[0].as_bytes().unwrap(), t[1].as_bytes().unwrap());
            let pages = t[2].as_seq().unwrap();
            let ints = |v: &Value| -> Vec<usize> {
                v.as_seq().unwrap().iter().map(|x| x.as_int().unwrap() as usize).collect()
            };
            let ok_pages = ints(&pages[0]) == built.pages.0 && ints(&pages[1]) == built.pages.1;
            let dc = first_diff(gcpu, &built.cpu);
            let dg = first_diff(ggpu, &built.gpu);
            eprintln!("{ctx}: cpu {} vs {} first diff {:?}; gpu {} vs {} first diff {:?}; pages {}",
                      gcpu.len(), built.cpu.len(), dc, ggpu.len(), built.gpu.len(), dg,
                      if ok_pages { "same" } else { "DIFFER" });
            if dc.is_some() || dg.is_some() || !ok_pages {
                if let Ok(d) = std::env::var("WRITER_DUMP") {
                    let _ = std::fs::write(format!("{d}/{case}_{lv}_cpu_py.bin"), gcpu);
                    let _ = std::fs::write(format!("{d}/{case}_{lv}_cpu_rs.bin"), &built.cpu);
                    let _ = std::fs::write(format!("{d}/{case}_{lv}_gpu_py.bin"), ggpu);
                    let _ = std::fs::write(format!("{d}/{case}_{lv}_gpu_rs.bin"), &built.gpu);
                }
                failures.push(ctx.clone());
                continue;
            }
            drop(br);
            // ---------------------------------------------------------------- write_resource (stored bytes)
            let level = wr.args.get(2).and_then(|l| l.as_int()).unwrap_or(9) as u32;
            let stored = syn.write(&order, level).unwrap();
            let gold = wr.result.as_bytes().unwrap();
            let (a, b) = (Rsc8::parse(gold).unwrap(), Rsc8::parse(&stored).unwrap());
            assert_eq!(a.virtual_(), b.virtual_(), "{ctx}: inflated cpu");
            assert_eq!(a.physical(), b.physical(), "{ctx}: inflated gpu");
            assert_eq!(a.cpu_pages, b.cpu_pages, "{ctx}: cpu pages");
            assert_eq!(a.gpu_pages, b.gpu_pages, "{ctx}: gpu pages");
            assert_eq!(&gold[..16], &stored[..16], "{ctx}: header");
            eprintln!("{ctx}: stored {} vs {} bytes ({})", gold.len(), stored.len(),
                      if gold == stored.as_slice() { "identical" } else { "zlib differs, inflated identical" });
        }
    }
    assert!(failures.is_empty(), "byte mismatches: {failures:?}");
}
