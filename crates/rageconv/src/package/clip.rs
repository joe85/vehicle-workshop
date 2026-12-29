//! Loose RSC8 v65. One native clip, animation dictionary, layer and sequence.
use super::*;

pub(super) type Key = [f32; 4];
pub(super) struct Track {
    pub bone: u32,
    pub rotation: bool,
    pub keys: Vec<Key>,
}
impl Track {
    pub(super) fn joint_mask(&self) -> u8 {
        if self.rotation { 0x07 } else { 0x70 }
    }
}
pub(super) struct Motion {
    pub duration: f32,
    pub tracks: Vec<Track>,
}

fn word(bytes: &mut Vec<u8>, x: u16) {
    bytes.extend(x.to_le_bytes());
}
fn scalar(bytes: &mut Vec<u8>, x: f32) {
    bytes.extend(x.to_le_bytes());
}

fn sequence(tracks: &[Track]) -> Result<Vec<u8>> {
    let frames = tracks[0].keys.len();
    let mut ids: [Vec<u16>; 11] = Default::default();
    let mut params: [Vec<u8>; 11] = Default::default();
    let mut channels = Vec::new();
    for (i, t) in tracks.iter().enumerate() {
        let id = (i as u16) << 2;
        let first = t.keys[0];
        if t.rotation
            && t.keys
                .iter()
                .all(|k| (0..4).all(|s| (k[s] - first[s]).abs() <= 1e-6))
        {
            ids[0].push(id);
            for &x in &first[..3] {
                scalar(&mut params[0], x);
            }
            continue;
        }
        for s in 0..3 {
            let (min, max) = t.keys.iter().fold((first[s], first[s]), |(lo, hi), k| {
                (lo.min(k[s]), hi.max(k[s]))
            });
            let key = id + s as u16;
            if max - min <= 1e-6 {
                ids[2].push(key);
                scalar(&mut params[2], first[s]);
            } else {
                let scale = (max - min) / 65535.;
                ids[4].push(key);
                params[4].extend(16u32.to_le_bytes());
                scalar(&mut params[4], scale);
                scalar(&mut params[4], min);
                channels.push((i, s, min, scale));
            }
        }
        if t.rotation {
            ids[7].push(id | 3);
        }
    }
    if channels.is_empty() {
        return Err("Roof clip has no motion".into());
    }
    let frame_size = (channels.len() * 2).next_multiple_of(4);
    if frame_size * frames > 65535 {
        return Err("Roof sequence exceeds one streaming page".into());
    }
    let mut block = vec![0; 32];
    for data in params {
        block.extend(data);
    }
    let parameters = block.len() - 32;
    for frame in 0..frames {
        let end = block.len() + frame_size;
        for &(i, s, base, scale) in &channels {
            let v = tracks[i].keys[frame][s];
            word(&mut block, ((v - base) / scale).round() as u16);
        }
        block.resize(end, 0);
    }
    for list in &ids {
        word(&mut block, list.len() as u16);
    }
    for mut list in ids {
        list.resize(list.len().next_multiple_of(4), (tracks.len() as u16) << 2);
        for id in list {
            word(&mut block, id);
        }
    }
    let size = block.len() as u32;
    put(&mut block, 4, size - 32);
    put(&mut block, 12, parameters as u32);
    put(&mut block, 16, size);
    put(&mut block, 20, 2 | (frames as u32) << 16);
    put(&mut block, 24, frame_size as u32);
    put(&mut block, 28, (channels.len() as u32) * 16 | (11 << 16));
    Ok(block)
}

fn alloc(data: &mut Vec<u8>, alignment: usize, len: usize) -> usize {
    let at = data.len().next_multiple_of(alignment);
    data.resize(at + len, 0);
    at
}
fn ptr(data: &mut [u8], at: usize, dest: usize) {
    set(data, at, 0x50000000 + dest as u64);
}
fn string(data: &mut Vec<u8>, at: usize, text: &str, with_length: bool) {
    let start = data.len();
    data.extend(text.as_bytes());
    data.push(0);
    ptr(data, at, start);
    if with_length {
        let len = text.len() as u32;
        put(data, at + 8, len | ((len + 1) << 16));
        put(data, at + 12, 1);
    }
}

pub(super) fn encode(dict: &str, clip: &str, mut motion: Motion) -> Result<Vec<u8>> {
    let tracks = &mut motion.tracks;
    tracks.sort_by_key(|t| (!t.rotation, t.bone));
    let frames = tracks[0].keys.len() as u32;
    let duration = motion.duration.to_bits();
    let block = sequence(tracks)?;
    let adict = format!("{dict}-0");
    let anim = format!("{dict}@{clip}");
    let clip_key = ((j(dict) as u64) << 32) | j(clip) as u64;
    let anim_key = j(&anim);
    let mut d = Vec::new();
    let root = alloc(&mut d, 16, 0xb0);
    let c = alloc(&mut d, 16, 0x90);
    let ad = alloc(&mut d, 16, 0x70);
    let a = alloc(&mut d, 16, 0x70);
    let sequences = alloc(&mut d, 8, 8);
    let table = alloc(&mut d, 8, 12 * tracks.len());
    let tags = alloc(&mut d, 8, 0x30);
    let props = alloc(&mut d, 8, 0x30);
    let cn = alloc(&mut d, 8, 0x18);
    let an = alloc(&mut d, 8, 0x18);
    let cb = alloc(&mut d, 8, 11 * 8);
    let ab = alloc(&mut d, 8, 11 * 8);
    let entry = alloc(&mut d, 8, 0x10);
    let part = alloc(&mut d, 8, 0x18);
    let layer = alloc(&mut d, 8, 0x38);
    let seq = alloc(&mut d, 16, 0);
    d.extend(&block);
    alloc(&mut d, 16, 0);

    // Clip and animation dictionaries each contain one entry in an 11-bucket map.
    for (at, name, buckets, node, key, target) in [
        (root, dict, cb, cn, clip_key, c),
        (ad, adict.as_str(), ab, an, anim_key as u64, a),
    ] {
        string(&mut d, at + 0x38, name, true);
        ptr(&mut d, at + 0x48, buckets);
        put(&mut d, at + 0x50, 11);
        put(&mut d, at + 0x58, 1);
        put(&mut d, at + 0x68, j(name));
        put(&mut d, at + 0x6c, 2);
        ptr(&mut d, buckets + (key % 11) as usize * 8, node);
        set(&mut d, node, key);
        ptr(&mut d, node + 8, target);
    }
    put(&mut d, 0x5c, 0x01000000);
    ptr(&mut d, 0x70, entry);
    put(&mut d, 0x78, 0x10001);
    put(&mut d, 0x90, 1);
    put(&mut d, 0x94, 0x01000000);
    ptr(&mut d, entry, ad);
    put(&mut d, entry + 8, j(&adict));
    put(&mut d, entry + 12, 1);

    put(&mut d, c + 0x10, 1);
    ptr(&mut d, c + 0x18, root);
    put(&mut d, c + 0x20, 2);
    string(&mut d, c + 0x28, "pack:/roof.clip", true);
    ptr(&mut d, c + 0x40, tags);
    ptr(&mut d, c + 0x48, props);
    set(&mut d, c + 0x58, clip_key);
    ptr(&mut d, c + 0x68, part);
    put(&mut d, c + 0x70, 0x10001);
    put(&mut d, c + 0x78, duration);
    for list in [tags, props] {
        ptr(&mut d, list + 0x10, c);
        put(&mut d, list + 0x20, 1);
    }
    ptr(&mut d, part, layer);
    put(&mut d, part + 8, 0x10001);
    put(&mut d, part + 16, duration);
    ptr(&mut d, layer, a);
    put(&mut d, layer + 8, anim_key);
    put(&mut d, layer + 0x2c, duration);
    put(&mut d, layer + 0x30, 1f32.to_bits());

    put(&mut d, a + 0x10, 2);
    ptr(&mut d, a + 0x18, ad);
    put(&mut d, a + 0x20, 0x140);
    put(&mut d, a + 0x24, frames * 0x10001);
    put(&mut d, a + 0x28, duration);
    string(&mut d, a + 0x30, &format!("pack:/{anim}.anim"), false);
    put(&mut d, a + 0x48, block.len() as u32);
    ptr(&mut d, a + 0x50, sequences);
    ptr(&mut d, sequences, seq);
    put(&mut d, a + 0x58, 0x10001);
    ptr(&mut d, a + 0x60, table);
    put(&mut d, a + 0x68, (tracks.len() as u32) * 0x10001);
    for (i, t) in tracks.iter().enumerate() {
        let at = table + i * 12;
        put(&mut d, at, t.bone);
        put(
            &mut d,
            at + 4,
            if t.rotation { 0x98e1750c } else { 0xf791a95f },
        );
        put(&mut d, at + 8, if t.rotation { 0 } else { 2 });
    }
    let pages = alloc(&mut d, 16, 0x20);
    if d.len() > 0xfff0 {
        return Err("Roof dictionary exceeds one streaming page".into());
    }
    ptr(&mut d, 8, pages);
    d[pages + 8] = 1;
    Ok(loose(0x41, d, &[]))
}
