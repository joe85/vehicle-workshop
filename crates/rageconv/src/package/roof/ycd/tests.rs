use super::*;
use crate::package::clip::encode;

// A custom-named, three-frame folding joint with an X translation and a
// rotation around Y. No game files or test-specific vehicle names needed.
fn fixture() -> Vec<u8> {
    let mut d = vec![0; 0x300];
    let ptr = |d: &mut [u8], at, offset: u64| set(d, at, 0x50000000 + offset);
    ptr(&mut d, 0x28, 0x40);
    put(&mut d, 0x30, 0x10001);
    ptr(&mut d, 0x40, 0x48);
    put(&mut d, 0x48, j("fold"));
    ptr(&mut d, 0x50, 0x60);
    d[0x70] = 1;
    ptr(&mut d, 0xb0, 0xd0);
    put(&mut d, 0xbc, 2f32.to_bits());
    put(&mut d, 0xc0, 1f32.to_bits());
    put(&mut d, 0xe4, 3);
    put(&mut d, 0xe8, 2f32.to_bits());
    ptr(&mut d, 0x110, 0x130);
    put(&mut d, 0x118, 0x10001);
    ptr(&mut d, 0x120, 0x138);
    put(&mut d, 0x128, 0x20002);
    ptr(&mut d, 0x130, 0x140);
    put(&mut d, 0x138, 37);
    put(&mut d, 0x13c, 37 | (1 << 24));

    put(&mut d, 0x144, 8 + 24 + 18 + 24);
    put(&mut d, 0x14c, 8);
    put(&mut d, 0x154, 3 << 16);
    put(&mut d, 0x158, 8);
    for i in 0..3 {
        put(&mut d, 0x168 + 8 * i, (i as f32 * 0.5).to_bits());
        put(&mut d, 0x16c + 8 * i, (i as f32 * 0.25).to_bits());
    }
    // Static rotation X,Z. Raw translation X and rotation Y. Derive W.
    put(&mut d, 0x184, 0x20002);
    d[0x18e] = 1;
    put(&mut d, 0x192, 4 | (6 << 16));
    put(&mut d, 0x19a, 5 << 16);
    d[0x1a2] = 7;
    d
}

#[test]
fn sliding_panel_enables_translation_only_on_its_own_joint() -> Result<()> {
    let motion = decode(&fixture(), "fold")?;
    let channels: Vec<_> = motion.tracks.iter().map(|t| (1, t.joint_mask())).collect();
    for table in [16, 96, 256] {
        let mut body = vec![0; table + 3 * 80];
        let flags = table + 80 + 64;
        put(&mut body, flags, 0x0003_c007);
        let mut expected = body.clone();
        put(&mut expected, flags, 0x0003_c077);
        enable_channels(&mut body, table, &channels)?;
        assert_eq!(body, expected);
        assert!(enable_channels(&mut body[..flags], table, &channels).is_err());
    }
    Ok(())
}

#[test]
fn custom_clip_becomes_model_specific_native_roof() -> Result<()> {
    let source = fixture();
    assert!(decode(&source, "roof").is_err());
    let motion = decode(&source, "fold")?;
    assert_eq!(motion.duration, 2.);
    assert_eq!(motion.tracks[0].keys[1][0], 0.5);
    assert!((motion.tracks[1].keys[2][3] - 0.75f32.sqrt()).abs() < 1e-6);
    let dict = "va_roadster_gta5";
    let file = encode(dict, "roof", motion)?;
    assert_eq!(&file[..8], b"RSC8\x41\x1f\0\0");
    let d = &file[16..];
    assert_eq!(u(d, 0x68), j(dict));
    assert_eq!(
        q(d, 0xb0 + 0x58),
        ((j(dict) as u64) << 32) | j("roof") as u64
    );
    assert_eq!(u(d, 0x1b0 + 0x24), 0x30003);
    assert_eq!(u(d, 0x1b0 + 0x28), 2f32.to_bits());
    let seq = resolve(d, q(d, 0x220), 32)?;
    assert_eq!(u16at(seq, 22), 3);
    assert_eq!(u16at(seq, 24), 4);
    let rows = resolve(d, q(d, 0x220) + 32 + u(seq, 12) as u64, 12)?;
    assert_eq!(u(rows, 0), 0);
    assert_eq!(u(rows, 4), 0x80008000);
    assert_eq!(u(rows, 8), u32::MAX);
    Ok(())
}

#[test]
fn invalid_clips_do_not_produce_native_packages() {
    let source = fixture();
    for end in 0..0x1aa {
        assert!(decode(&source[..end], "fold").is_err());
    }
    let mut bad = source.clone();
    set(&mut bad, 0x130, u64::MAX);
    assert!(decode(&bad, "fold").is_err());
    let mut cycle = source.clone();
    set(&mut cycle, 0x58, 0x50000048);
    assert!(decode(&cycle, "other").is_err());
    let mut static_clip = source;
    static_clip[0x168..0x180].fill(0);
    assert!(encode("va_static", "roof", decode(&static_clip, "fold").unwrap()).is_err());
}

#[test]
fn delta_chunks_are_bounded_and_reset_slope() -> Result<()> {
    let mut keys = vec![[0.; 4]; 65];
    // Two 1-bit offsets, two 3-bit initial values (3 and 5), 63 zero changes.
    let mut stream = vec![0xff; 9];
    stream[0] = (3 << 2) | (5 << 5);
    delta(&stream, 65, 0x0301, 2., 1., &mut keys, 1)?;
    assert!(keys[..64].iter().all(|k| k[1] == 7.));
    assert_eq!(keys[64][1], 11.);
    assert!(delta(&stream[..1], 65, 0x0301, 2., 1., &mut keys, 1).is_err());
    Ok(())
}
