//! synth's port of numpy.linalg.eigh (LAPACK dsyevd) against numpy on random symmetric 3x3 matrices
//! ($RAGECONV_GOLDEN/eigh_samples.json, written by the writer golden script).
use rageconv::gta6::synth::eigh3_vectors;

fn f(h: &str) -> f64 {
    f64::from_le_bytes(u64::from_str_radix(h, 16).unwrap().to_be_bytes())
}

#[test]
fn eigh_matches_numpy() {
    let p = rageconv::golden::dir().join("eigh_samples.json");
    let Ok(s) = std::fs::read_to_string(&p) else {
        eprintln!("{} missing, skipping", p.display());
        return;
    };
    let j: serde_json::Value = serde_json::from_str(&s).unwrap();
    let (mut exact, mut close, mut bad, mut zero_sign) = (0, 0, 0, 0);
    for (k, e) in j.as_array().unwrap().iter().enumerate() {
        let c: Vec<f64> = e["c"].as_array().unwrap().iter().map(|x| f(x.as_str().unwrap())).collect();
        let v: Vec<f64> = e["v"].as_array().unwrap().iter().map(|x| f(x.as_str().unwrap())).collect();
        let m = [[c[0], c[1], c[2]], [c[3], c[4], c[5]], [c[6], c[7], c[8]]];
        let got = eigh3_vectors(m);
        let g: Vec<f64> = got.iter().flatten().copied().collect();
        let err = g.iter().zip(&v).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        let zsign = g.iter().zip(&v).filter(|(a, b)| **a == 0.0 && **b == 0.0 && a.to_bits() != b.to_bits()).count();
        if zsign > 0 {
            zero_sign += 1;
            if zero_sign < 4 {
                eprintln!("#{k}: zero sign\n  c {c:?}\n  got {g:?}\n  exp {v:?}");
            }
        }
        if g == v {
            exact += 1;
        } else if err < 1e-12 {
            close += 1;
        } else {
            bad += 1;
            if bad < 5 {
                eprintln!("#{k}: err {err:e}\n  got {g:?}\n  exp {v:?}");
            }
        }
    }
    eprintln!("eigh: exact {exact} close {close} bad {bad} zero-sign {zero_sign}");
    assert_eq!(bad, 0);
    assert_eq!(zero_sign, 0);
}
