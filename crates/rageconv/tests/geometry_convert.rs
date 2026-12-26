//! Golden tests: rageconv.convert.{geometry,tangents} and rageconv.gta6.vertex_requirements.
mod geometry_util;
use geometry_util::*;
use rageconv::convert::geometry::{metrics, repair_mesh_normals, translate_geometry};
use rageconv::convert::tangents::derive_tangents;
use rageconv::geometry::encode::EncodedGeometry;
use rageconv::golden::assert_same;
use rageconv::gta6::vertex_requirements::{fill_missing, required_slots};
use rageconv::ir::{ConversionReport, Geometry, VertexData};
use rageconv::pyobj::{FromValue, ToValue};
use rageconv::value::Value;

fn s(v: Option<&Value>) -> String {
    v.and_then(|x| x.as_str()).unwrap_or("").to_string()
}

#[test]
fn derive_tangents_golden() {
    each("rageconv.convert.tangents.derive_tangents", |case, i, r| {
        let a = |k: usize| r.args[k].as_nd().unwrap().clone();
        let (t, st) = derive_tangents(&a(0), &a(1), &a(2), &a(3));
        let got = Value::Tuple(vec![Value::Nd(t), Value::Dict(st.to_dict())]);
        assert_same(
            &r.result,
            &got,
            &strict(),
            &format!("{case} derive_tangents #{i}"),
        );
    });
}

#[test]
fn translate_geometry_golden() {
    each_reported(
        "rageconv.convert.geometry.translate_geometry",
        |case, i, r| {
            let g = Geometry::from_value(r.arg(0, "g").unwrap()).unwrap();
            let pc = r.arg(1, "palette_count").unwrap().as_int().unwrap() as i64;
            let wh = s(r.arg(3, "where"));
            let bm = r
                .kwargs
                .get("bone_map")
                .filter(|v| !v.is_none())
                .map(int_list);
            let nis = r
                .kwargs
                .get("needs_index_stream")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let sb = r
                .kwargs
                .get("stream_bones")
                .map(int_list)
                .unwrap_or_default();
            let ib = r
                .kwargs
                .get("isolate_bones")
                .map(int_list)
                .unwrap_or_default();
            let mut rep = ConversionReport::default();
            let t = translate_geometry(&g, pc, &mut rep, &wh, bm.as_deref(), nis, &sb, &ib, &[])
                .unwrap_or_else(|e| panic!("{case} #{i}: {e}"));
            let got = Value::Tuple(vec![t.enc.to_value(), Value::Dict(t.metrics)]);
            let ctx = format!("{case} translate_geometry #{i} ({wh})");
            assert_same(&r.result, &got, &strict(), &ctx);
            assert_eq!(report_items(&rep), r.report_added, "{ctx}: report");
        },
    );
}

#[test]
fn metrics_golden() {
    each("rageconv.convert.geometry.metrics", |case, i, r| {
        let vd = VertexData::from_value(&r.args[0]).unwrap();
        let idx = r.args[1].as_nd().unwrap().clone();
        let enc = EncodedGeometry::from_value(&r.args[2]).unwrap();
        let m = metrics(&vd, &idx, &enc).unwrap();
        assert_same(
            &r.result,
            &Value::Dict(m),
            &strict(),
            &format!("{case} metrics #{i}"),
        );
    });
}

#[test]
fn repair_mesh_normals_golden() {
    each_reported(
        "rageconv.convert.geometry.repair_mesh_normals",
        |case, i, r| {
            let vd = VertexData::from_value(&r.args[0]).unwrap();
            let tris = r.args[1].as_nd().unwrap().clone();
            let wh = s(r.arg(3, "where"));
            let mut rep = ConversionReport::default();
            let out = repair_mesh_normals(&vd, &tris, &mut rep, &wh);
            let ctx = format!("{case} repair_mesh_normals #{i}");
            assert_same(&r.result, &out.to_value(), &strict(), &ctx);
            assert_eq!(report_items(&rep), r.report_added, "{ctx}: report");
        },
    );
}

#[test]
fn fill_missing_golden() {
    each_reported(
        "rageconv.gta6.vertex_requirements.fill_missing",
        |case, i, r| {
            let vd = VertexData::from_value(&r.args[0]).unwrap();
            let tris = r.args[1].as_nd().unwrap().clone();
            let h = r.arg(2, "shader_hash").unwrap().as_int().unwrap() as u32;
            let wh = s(r.arg(4, "where"));
            let mut rep = ConversionReport::default();
            let out = fill_missing(&vd, &tris, h, &mut rep, &wh, None);
            let ctx = format!("{case} fill_missing #{i}");
            assert_same(&r.result, &out.to_value(), &strict(), &ctx);
            assert_eq!(report_items(&rep), r.report_added, "{ctx}: report");
        },
    );
}

#[test]
fn required_slots_golden() {
    each(
        "rageconv.gta6.vertex_requirements.required_slots",
        |case, i, r| {
            let h = r.args[0].as_int().unwrap() as u32;
            let got = match required_slots(h, None) {
                Some(v) => Value::List(v.into_iter().map(|x| Value::Int(x as i128)).collect()),
                None => Value::None,
            };
            assert_same(
                &r.result,
                &got,
                &strict(),
                &format!("{case} required_slots #{i}"),
            );
        },
    );
}
