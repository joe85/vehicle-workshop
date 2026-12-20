//! Golden test: rageconv.convert.wheels.extract_wheels.
mod geometry_util;
use geometry_util::*;
use rageconv::convert::wheels::{extract_wheels, py_round};
use rageconv::golden::assert_same;
use rageconv::ir::Fragment;
use rageconv::pyobj::FromValue;

#[test]
fn extract_wheels_golden() {
    each("rageconv.convert.wheels.extract_wheels", |case, i, r| {
        let frag = Fragment::from_value(r.args[0].at("fragment")).unwrap();
        let got = extract_wheels(&frag).unwrap();
        assert_same(
            &r.result,
            &got,
            &strict(),
            &format!("{case} extract_wheels #{i}"),
        );
    });
}

#[test]
fn python_round() {
    assert_eq!(py_round(0.12345, 4), 0.1235); // 0.12345 is above the tie in binary
    assert_eq!(py_round(2.675, 2), 2.67);
    assert_eq!(py_round(-0.00001, 4), -0.0);
}
