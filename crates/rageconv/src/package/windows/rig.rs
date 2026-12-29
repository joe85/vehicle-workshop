//! Native 1.0.2.1 pose rig. Each input is a normalized window position.
//! The engine samples both tracks in either direction, including partial rolls.
use super::*;
use rageconv::gta6::window_tracks::{Windows, PANES};

const SIGNALS: [u32; 4] = [0x2472d38a, 0x4da01f08, 0x1f7449a5, 0xa0c24547];

fn section(kind: u32, mut bytes: Vec<u8>) -> Vec<u8> {
    let mut header = pack([kind, bytes.len() as u32 + 8]);
    header.append(&mut bytes);
    header
}

fn table(kind: u32, rows: &[u32], width: usize) -> Vec<u8> {
    let mut payload = pack([(rows.len() / width) as u32]);
    payload.extend(pack(rows.iter().copied()));
    section(kind, payload)
}

pub(super) fn build(path: &str, windows: &Windows) -> Result<Vec<u8>> {
    let mut constants = Vec::new();
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    let mut links = Vec::new();
    let mut signals = Vec::new();
    let mut ops = vec![0x85000000u32];
    let mut params = vec![];
    // Five packed samples per channel. Each window uses one input register,
    // three translation registers and four rotation registers.
    let count = windows.0.iter().flatten().count() as u32;
    if count == 0 {
        return Err("Empty window track list".into());
    }
    let base = count * 5 * 7;
    for (idx, track) in windows.0.iter().enumerate() {
        let Some(track) = track else { continue };
        let signal = SIGNALS[idx];
        let bone = j(&format!("{}_mover", PANES[idx]));
        let input = base + inputs.len() as u32 * 8;
        inputs.push((signal, 0x100 | (input << 16)));
        signals.extend([0xd76d5429, signal, 0x1856a200, signal]);
        if track
            .closed
            .iter()
            .chain(&track.delta)
            .chain(&track.tilt)
            .any(|v| !v.is_finite() || v.abs() > 10.)
        {
            return Err("Invalid window position".into());
        }
        if track.offsets[0] != [0.; 3]
            || track
                .offsets
                .iter()
                .flatten()
                .any(|x| !x.is_finite() || x.abs() > 0.061)
        {
            return Err("Invalid window clearance offset".into());
        }
        let angle = track.tilt.iter().map(|x| x * x).sum::<f32>().sqrt();
        if angle > 0.5 {
            return Err("Invalid window tilt".into());
        }
        for channel in 0..2u32 {
            let target = input + 1 + 3 * channel;
            outputs.push(((channel, bone), (0x300 + channel) | (target << 16)));
            links.extend([
                0xd76d5429,
                signal,
                [0x01166164, 0x74893be4][channel as usize],
                bone,
            ]);
            let offset = 4 + base * 4 + params.len() as u32;
            // Vector and quaternion keyframes, driven by the same input.
            ops.push(((0x82 + channel) << 24) | offset);
            params.extend(pack([target | (input << 16), 0, 5]));
            let mut indices = Vec::new();
            for i in 0..5 {
                let t = i as f32 * 0.25;
                params.extend(t.to_le_bytes());
                indices.extend((constants.len() as u16).to_le_bytes());
                if channel == 0 {
                    constants.extend((0..3).map(|k| {
                        (track.closed[k] + t * track.delta[k] + track.offsets[i][k]).to_bits()
                    }));
                } else {
                    let (sin, cos) = (0.5 * t * angle).sin_cos();
                    let factor = if angle == 0. { 0. } else { sin / angle };
                    constants.extend(track.tilt.map(|v| (factor * v).to_bits()));
                    constants.push(cos.to_bits());
                }
            }
            params.extend(indices);
        }
    }
    ops.push(0xff000000);
    let mut code = pack([ops.len() as u32 + 1, base + count * 8]);
    code.extend(pack(ops));
    let mut data = pack([base << 16]);
    data.extend(pack(constants));
    data.extend(params);
    inputs.sort_unstable();
    outputs.sort_unstable();
    let mut props = vec![];
    let mut values = Vec::new();
    for (id, v) in [
        (0xa0c37548, pack([0xdd245b9c])),
        (0xc9e2bfa4, format!("{path}\0").into_bytes()),
        (0x868fee9a, pack([j(path)])),
        (0xacbbb725, pack([0])),
        (0xc686f467, pack([3])),
    ] {
        props.extend([id, values.len() as u32 | ((v.len() as u32) << 16)]);
        values.extend(v);
    }
    let sections = [
        section(0xe636c3e9, code),
        table(
            0x2316833f,
            &inputs
                .into_iter()
                .flat_map(|(key, v)| [v, key])
                .collect::<Vec<_>>(),
            2,
        ),
        table(
            0x7224f987,
            &outputs
                .into_iter()
                .flat_map(|((_, key), v)| [v, key])
                .collect::<Vec<_>>(),
            2,
        ),
        section(0xb00f0959, data),
        table(0x74d00508, &props, 2),
        section(0x6257c371, values),
        table(0x89239217, &signals, 4),
        table(0xb42e477d, &[], 4),
        table(0x7e82b3fe, &links, 4),
    ];
    let mut buf = vec![0; 0x100];
    buf.extend(pack([0x30474952, 0x4c010c00, 0, 0, 9]));
    buf.resize(0x138, 0);
    for (i, s) in sections.into_iter().enumerate() {
        let rel = buf.len() as u32 - 0x100;
        put(&mut buf, 0x114 + i * 4, rel);
        buf.extend(s);
    }
    let len = buf.len() as u32;
    put(&mut buf, 0, 0x02474952);
    put(&mut buf, 4, len);
    put(&mut buf, 0x108, len);
    Ok(buf)
}

fn alloc(bytes: &mut Vec<u8>, size: usize) -> usize {
    let offset = bytes.len();
    bytes.resize(offset + size.next_multiple_of(16), 0);
    offset
}

pub(super) fn dictionary(stock: &[u8], rigs: BTreeMap<u32, Vec<u8>>) -> Vec<u8> {
    // Retain only the dictionary-level initialization and type information
    // from the pinned local resource. No stock controller nodes are published.
    const BASE: u64 = 0x50000000;
    let mut bytes = stock[..0x1d050].to_vec();
    let pages = alloc(&mut bytes, 32);
    let name = alloc(&mut bytes, 17);
    let buckets = alloc(&mut bytes, 11 * 8);
    set(&mut bytes, 8, BASE + pages as u64);
    put(&mut bytes, pages + 8, 1);
    set(&mut bytes, 0x38, BASE + name as u64);
    bytes[name..name + 16].copy_from_slice(DICT.as_bytes());
    set(&mut bytes, 0x48, BASE + buckets as u64);
    set(&mut bytes, 0x50, 11);
    set(&mut bytes, 0x58, (1 << 56) | rigs.len() as u64);
    put(&mut bytes, 0x68, j(DICT));
    for (key, blob) in rigs {
        let head = buckets + 8 * (key as usize % 11);
        let previous = q(&bytes, head);
        let node = alloc(&mut bytes, 24);
        let handle = alloc(&mut bytes, 48);
        let position = alloc(&mut bytes, blob.len());
        set(&mut bytes, head, BASE + node as u64);
        set(&mut bytes, node, key as u64);
        set(&mut bytes, node + 8, BASE + handle as u64);
        set(&mut bytes, node + 16, previous);
        put(&mut bytes, handle + 16, 1);
        set(&mut bytes, handle + 32, BASE + position as u64);
        bytes[position..position + blob.len()].copy_from_slice(&blob);
    }
    bytes.resize(bytes.len().next_multiple_of(65536), 0);
    loose(1, bytes, &[])
}

#[cfg(test)]
mod tests {
    use super::*;
    use rageconv::gta6::window_tracks::Track;
    #[test]
    fn independent_inputs_and_targets_even_for_a_single_rear_pane() {
        for i in 0..4 {
            let mut w = Windows::default();
            w.0[i] = Some(Track {
                closed: [0., 0., 0.25],
                delta: [0., 0., -0.375],
                tilt: [0., -0.35, 0.],
                clearance_mm: None,
                offsets: [[0.; 3], [0.; 3], [-0.0105, 0., 0.], [0.; 3], [0.; 3]],
            });
            let rig = build("test", &w).unwrap();
            let section = |idx: usize| 0x100 + u(&rig, 0x114 + 4 * idx) as usize;
            assert_eq!(u(&rig, section(1) + 8), 1);
            assert_eq!(u(&rig, section(1) + 16), SIGNALS[i]);
            assert_eq!(u(&rig, section(2) + 8), 2);
            let target = j(&format!("{}_mover", PANES[i]));
            assert_eq!(u(&rig, section(2) + 16), target);
            assert_eq!(u(&rig, section(2) + 24), target);
            let constants = section(3) + 12;
            let lateral = |i: usize| f32::from_bits(u(&rig, constants + 12 * i));
            assert_eq!(lateral(0), 0.);
            assert_eq!(lateral(4), 0.);
            assert!((lateral(2) + 0.0105).abs() < 1e-6);
            let y = f32::from_bits(u(&rig, constants + (15 + 16 + 1) * 4));
            assert!((y - (-0.175f32).sin()).abs() < 1e-6);
            for k in 0..5 {
                assert_eq!(
                    f32::from_bits(u(&rig, constants + 12 * k + 8)),
                    0.25 - 0.375 * (k as f32 / 4.)
                );
            }
        }
        assert!(build("test", &Windows::default()).is_err());
    }
    #[test]
    fn colliding_bucket_keeps_both_rigs_aligned() {
        let data = dictionary(
            &vec![0; 0x1d050],
            BTreeMap::from([(1, vec![7; 17]), (12, vec![9; 33])]),
        );
        let cpu = &data[16..];
        let ptr = |offset| q(cpu, offset) as usize - 0x50000000;
        let head = ptr(ptr(0x48) + 8);
        for (node, id, value) in [(head, 12, 9), (ptr(head + 16), 1, 7)] {
            assert_eq!(u(cpu, node), id);
            let offset = ptr(ptr(node + 8) + 32);
            assert_eq!(offset % 16, 0);
            assert_eq!(cpu[offset], value);
        }
        assert_eq!(cpu.len() % 65536, 0);
    }
}
