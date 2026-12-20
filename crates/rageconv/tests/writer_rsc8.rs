//! Rsc8::parse on the Python reference outputs: inflated CPU+GPU must equal the reference .zft (16-byte prefix +
//! RSC8 header + virtual + physical), and serialize -> parse must give back the same pages.
use rageconv::container::rsc8::Rsc8;
use rageconv::golden::CASES;

#[test]
fn rsc8_reference_roundtrip() {
    let root = rageconv::paths::root().join("work/rustport/reference");
    let mut n = 0;
    for case in CASES {
        for suffix in ["", "_mid", "_hi"] {
            let stored = root.join(case).join(format!("{case}_gta5{suffix}.#ft"));
            let Ok(data) = std::fs::read(&stored) else { continue };
            let inflated = std::fs::read(stored.with_extension("zft")).unwrap();
            let r = Rsc8::parse(&data).unwrap_or_else(|e| panic!("{}: {e}", stored.display()));
            let mut cat = r.virtual_();
            cat.extend(r.physical());
            assert_eq!(&inflated[16..], &cat[..], "{}", stored.display());
            let again = Rsc8::parse(&r.serialize(9, None)).unwrap();
            assert_eq!(again.cpu_pages, r.cpu_pages);
            assert_eq!(again.gpu_pages, r.gpu_pages);
            n += 1;
        }
    }
    eprintln!("rsc8: {n} reference resources");
}
