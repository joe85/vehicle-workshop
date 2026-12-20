//! Golden tests: rageconv.geometry.{encode,vertexblock,meshlets,bounds}.
mod geometry_util;
use geometry_util::*;
use rageconv::geometry::encode::{encode_geometry, EncodeOptions};
use rageconv::geometry::{bounds, meshlets as M, vertexblock as VB};
use rageconv::golden::assert_same;
use rageconv::ir::VertexData;
use rageconv::pyobj::{FromValue, ToValue};
use rageconv::value::Value;

#[test]
fn encode_geometry_golden() {
    each("rageconv.geometry.encode.encode_geometry", |case, i, r| {
        let vd = VertexData::from_value(r.arg(0, "vd").unwrap()).unwrap();
        let idx = r.arg(1, "indices").unwrap().as_nd().unwrap().clone();
        let iso = r
            .kwargs
            .get("isolate_bones")
            .map(int_list)
            .unwrap_or_default();
        let opts = EncodeOptions {
            palette_count: opt_int(r.kwargs.get("palette_count")),
            rigid_bone: opt_int(r.kwargs.get("rigid_bone")),
            isolate_bones: &iso,
            ..Default::default()
        };
        let enc = encode_geometry(&vd, &idx, &opts).unwrap_or_else(|e| panic!("{case} #{i}: {e}"));
        assert_same(
            &r.result,
            &enc.to_value(),
            &strict(),
            &format!("{case} encode_geometry #{i}"),
        );
    });
}

#[test]
fn vertexblock_encode_golden() {
    each("rageconv.geometry.vertexblock.encode", |case, i, r| {
        let vd = VertexData::from_value(r.arg(0, "vd").unwrap()).unwrap();
        let lay = match r.arg(1, "layout") {
            Some(v) if !v.is_none() => Some(VB::layout_from_value(v).unwrap()),
            _ => None,
        };
        let quant = match r.kwargs.get("quant") {
            Some(v) if !v.is_none() => Some(VB::quant_from_value(v).unwrap()),
            _ => None,
        };
        let ev = VB::encode(
            &vd,
            lay.as_ref(),
            quant.as_ref(),
            None,
            opt_int(r.kwargs.get("palette_count")),
            None,
            None,
        )
        .unwrap_or_else(|e| panic!("{case} #{i}: {e}"));
        assert_same(
            &r.result,
            &ev.to_value(),
            &strict(),
            &format!("{case} vertexblock.encode #{i}"),
        );
    });
}

fn meshlet_of(v: &Value) -> M::Meshlet {
    M::Meshlet {
        vertices: int_list(v.at("vertices"))
            .into_iter()
            .map(|x| x as usize)
            .collect(),
        triangles: v
            .at("triangles")
            .as_seq()
            .unwrap()
            .iter()
            .map(|t| {
                let l = int_list(t);
                [l[0] as usize, l[1] as usize, l[2] as usize]
            })
            .collect(),
    }
}

fn positions_f32(v: &Value) -> Vec<[f32; 3]> {
    let a = v.as_nd().unwrap();
    let f = a.as_f64_vec();
    f.chunks_exact(3)
        .map(|c| [c[0] as f32, c[1] as f32, c[2] as f32])
        .collect()
}

#[test]
fn meshlets_build_golden() {
    each("rageconv.geometry.meshlets.build", |case, i, r| {
        let mls: Vec<M::Meshlet> = r
            .arg(0, "meshlets")
            .unwrap()
            .as_seq()
            .unwrap()
            .iter()
            .map(meshlet_of)
            .collect();
        let pos = positions_f32(r.arg(1, "positions").unwrap());
        let pm = match r.kwargs.get("per_meshlet") {
            Some(v) if !v.is_none() => Some(
                int_list(v)
                    .into_iter()
                    .map(|x| x as u16)
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        };
        let hb = opt_int(r.kwargs.get("head_bits")).unwrap_or(0) as u32;
        let blk = M::build(&mls, &pos, pm.as_deref(), hb).unwrap();
        assert_same(
            &r.result,
            &blk.to_value(),
            &strict(),
            &format!("{case} meshlets.build #{i}"),
        );
    });
}

#[test]
fn meshlet_words_golden() {
    each("rageconv.geometry.bounds.meshlet_words", |case, i, r| {
        let pos = positions_f32(r.arg(0, "positions").unwrap());
        let t = int_list(r.arg(1, "tris").unwrap());
        let tris: Vec<[usize; 3]> = t
            .chunks_exact(3)
            .map(|c| [c[0] as usize, c[1] as usize, c[2] as usize])
            .collect();
        let verts: Vec<usize> = int_list(r.arg(2, "vertices").unwrap())
            .into_iter()
            .map(|x| x as usize)
            .collect();
        let (a, c, d) = bounds::meshlet_words(&pos, &tris, &verts).unwrap();
        let got = Value::Tuple(vec![
            Value::Int(a as i128),
            Value::Int(c as i128),
            Value::Int(d as i128),
        ]);
        assert_same(
            &r.result,
            &got,
            &strict(),
            &format!("{case} meshlet_words #{i}"),
        );
    });
}
