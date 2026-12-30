//! Bounded RSC7 reader for a named skeletal clip. All offsets refer to virtual data.
use super::*;
use super::super::clip::{Key, Motion, Track};
#[cfg(test)]
mod tests;
use rageconv::container::rsc7::size_from_flags;
use std::io::Read;

fn span(data: &[u8], at: usize, size: usize) -> Result<&[u8]> {
    data.get(at..at.checked_add(size).ok_or("YCD offset overflow")?)
        .ok_or_else(|| "Truncated YCD".into())
}
fn resolve(data: &[u8], address: u64, size: usize) -> Result<&[u8]> {
    let at = address
        .checked_sub(0x50000000)
        .ok_or("Invalid YCD pointer")?;
    span(data, at.try_into()?, size)
}
fn float(data: &[u8], at: usize) -> Result<f32> {
    let n = f32::from_bits(u(data, at));
    if !n.is_finite() {
        return Err("Non-finite YCD parameter".into());
    }
    Ok(n)
}
pub(super) fn read(path: &Path, name: &str) -> Result<Motion> {
    const LIMIT: usize = 32 << 20;
    let mut file = fs::File::open(path)?;
    let mut h = [0; 16];
    file.read_exact(&mut h)?;
    if &h[..4] != b"RSC7" || u(&h, 4) != 46 {
        return Err("Expected a GTA V YCD".into());
    }
    let sys = size_from_flags(u(&h, 8));
    let total = sys + size_from_flags(u(&h, 12));
    if total > LIMIT || file.metadata()?.len() > LIMIT as u64 {
        return Err("Roof dictionary too large".into());
    }
    let mut data = Vec::new();
    flate2::read::DeflateDecoder::new(file)
        .take(total as u64 + 1)
        .read_to_end(&mut data)?;
    if data.len() != total {
        return Err("Incorrect YCD resource size".into());
    }
    decode(&data[..sys], name)
}

fn decode(data: &[u8], name: &str) -> Result<Motion> {
    let root = span(data, 0, 0x40)?;
    let buckets = resolve(data, q(root, 0x28), u16at(root, 0x30) * 8)?;
    let mut seen = HashSet::new();
    let hash = j(name);
    for slot in buckets.chunks_exact(8) {
        let mut address = q(slot, 0);
        while address != 0 {
            if !seen.insert(address) || seen.len() > u16at(root, 0x32) {
                return Err("Invalid YCD clip chain".into());
            }
            let node = resolve(data, address, 0x18)?;
            address = q(node, 0x10);
            if u(node, 0) != hash {
                continue;
            }
            let clip = resolve(data, q(node, 8), 0x70)?;
            let (anim, part) = match clip[0x10] {
                1 => (q(clip, 0x50), &clip[0x58..]),
                2 if u16at(clip, 0x58) == 1 => {
                    let row = resolve(data, q(clip, 0x50), 24)?;
                    (q(row, 16), row)
                }
                _ => return Err("Expected one skeletal roof animation".into()),
            };
            let a = resolve(data, anim, 0x60)?;
            let (start, end, rate) = (float(part, 0)?, float(part, 4)?, float(part, 8)?);
            let duration = float(a, 0x18)?;
            if start.abs() > 1e-4
                || (end - duration).abs() > 1e-3
                || rate <= 0.
                || !(0.01..=300.).contains(&(duration / rate))
            {
                return Err("Invalid or trimmed roof clip".into());
            }
            let mut motion = animation(data, a, duration / rate)?;
            if clip[0x10] == 2 {
                let length = float(clip, 0x60)?;
                if (length - motion.duration).abs() > 1e-3 {
                    return Err("Incompatible roof clip timing".into());
                }
                motion.duration = length;
            }
            return Ok(motion);
        }
    }
    Err(format!("Missing clip {name}").into())
}

fn animation(data: &[u8], a: &[u8], duration: f32) -> Result<Motion> {
    let frames = u16at(a, 0x14);
    let stride = u16at(a, 0x16);
    let blocks = u16at(a, 0x48);
    let count = u16at(a, 0x58);
    if frames < 2
        || count == 0
        || count > 1024
        || count * frames > 1_000_000
        || blocks == 0
        || (blocks > 1 && (stride == 0 || stride * (blocks - 1) >= frames))
    {
        return Err("Invalid or oversized roof animation".into());
    }
    let mut tracks = Vec::with_capacity(count);
    for row in resolve(data, q(a, 0x50), count * 4)?.chunks_exact(4) {
        if row[3] > 1 {
            return Err("Expected only rotation and translation tracks".into());
        }
        tracks.push(Track {
            bone: u16at(row, 0) as u32,
            rotation: row[3] == 1,
            keys: vec![[0., 0., 0., 1.]; frames],
        });
    }
    let table = resolve(data, q(a, 0x40), blocks * 8)?;
    for i in 0..blocks {
        let addr = q(table, i * 8);
        let header = resolve(data, addr, 32)?;
        let payload = resolve(data, addr + 32, u(header, 4) as usize)?;
        let start = i * stride;
        let end = if i + 1 == blocks {
            frames
        } else {
            start + stride
        };
        sequence(header, payload, &mut tracks, start..end)?;
    }
    Ok(Motion { duration, tracks })
}

fn take<'a>(p: &mut &'a [u8], size: usize) -> Result<&'a [u8]> {
    let field = span(p, 0, size)?;
    *p = &p[size..];
    Ok(field)
}
fn bits(data: &[u8], pos: usize, width: usize) -> Result<u32> {
    if width > 32 {
        return Err("Invalid YCD bit width".into());
    }
    let n = ((pos % 8) + width).div_ceil(8);
    let mut bytes = [0; 8];
    bytes[..n].copy_from_slice(span(data, pos / 8, n)?);
    Ok(((u64::from_le_bytes(bytes) >> (pos % 8)) & ((1u64 << width) - 1)) as u32)
}
fn missing(v: Key) -> f32 {
    (1. - v[0] * v[0] - v[1] * v[1] - v[2] * v[2])
        .max(0.)
        .sqrt()
}
fn sequence(
    h: &[u8],
    data: &[u8],
    tracks: &mut [Track],
    range: std::ops::Range<usize>,
) -> Result<()> {
    let count = u16at(h, 0x16);
    let size = u16at(h, 0x18);
    if count < range.len() || count > range.len() + 1 {
        return Err("Unexpected YCD sequence length".into());
    }
    let mut tail = data;
    let mut params = take(&mut tail, u(h, 12) as usize)?;
    let frames = take(&mut tail, size * count)?;
    let counts = take(&mut tail, 9 * 2)?;
    let mut bit = 0;
    let mut mask = vec![0u8; tracks.len()];
    for kind in 0..9 {
        let n = u16at(counts, kind * 2);
        let ids = take(&mut tail, n.next_multiple_of(4) * 2)?;
        for i in 0..n {
            let id = u16at(ids, i * 2);
            let (index, slot) = (id >> 2, id & 3);
            let track = tracks.get_mut(index).ok_or("Unknown YCD track")?;
            let keys = &mut track.keys[range.clone()];
            let used = &mut mask[index];
            if kind >= 7 {
                // Some exporters write the fourth component as well as a reconstruction hint.
                if *used == 15 && track.rotation {
                    continue;
                }
                if !track.rotation || *used != 7 {
                    return Err("Invalid YCD quaternion".into());
                }
                for key in keys {
                    let w = missing(*key);
                    key.copy_within(slot..3, slot + 1);
                    key[slot] = w;
                }
                *used = 15;
                continue;
            }
            if *used & (1 << slot) != 0 {
                return Err("Duplicate YCD channel".into());
            }
            *used |= 1 << slot;
            if kind <= 1 {
                let p = take(&mut params, 12)?;
                let mut k = [float(p, 0)?, float(p, 4)?, float(p, 8)?, 0.];
                if kind == 0 {
                    k[3] = missing(k);
                }
                keys.fill(k);
                *used = 15;
                continue;
            }
            let mut width = 0;
            let mut scale = 1.;
            let mut bias = 0.;
            let mut lookup = None;
            match kind {
                2 => bias = float(take(&mut params, 4)?, 0)?,
                3 => width = 32,
                4 => {
                    let p = take(&mut params, 12)?;
                    width = u(p, 0) as usize;
                    scale = float(p, 4)?;
                    bias = float(p, 8)?;
                }
                5 => {
                    let p = take(&mut params, 20)?;
                    width = u(p, 0) as usize;
                    let entry = u(p, 4) as usize;
                    if !(1..=32).contains(&entry) {
                        return Err("Invalid YCD table width".into());
                    }
                    scale = float(p, 12)?;
                    bias = float(p, 16)?;
                    lookup = Some((take(&mut params, u(p, 8) as usize * 4)?, entry));
                }
                6 => {
                    let p = take(&mut params, 16)?;
                    let words = u(p, 0).checked_sub(4).ok_or("Short YCD delta header")?;
                    let stream = take(&mut params, words as usize * 4)?;
                    delta(
                        stream,
                        count,
                        u(p, 4),
                        float(p, 8)?,
                        float(p, 12)?,
                        keys,
                        slot,
                    )?;
                    continue;
                }
                _ => unreachable!(),
            }
            if width > 32 || bit + width > size * 8 {
                return Err("Short YCD frame".into());
            }
            for (frame, key) in keys.iter_mut().enumerate() {
                let mut v = bits(frames, frame * size * 8 + bit, width)?;
                if let Some((table, entry)) = lookup {
                    v = bits(table, v as usize * entry, entry)?;
                }
                key[slot] = if kind == 3 {
                    f32::from_bits(v)
                } else {
                    v as f32 * scale + bias
                };
            }
            bit += width;
        }
    }
    if mask.contains(&0) {
        return Err("Empty YCD track".into());
    }
    Ok(())
}

// Each 64-frame chunk starts with an absolute value and zero slope.
// Subsequent entries store signed differences of the slope.
fn delta(
    data: &[u8],
    count: usize,
    widths: u32,
    scale: f32,
    bias: f32,
    keys: &mut [Key],
    slot: usize,
) -> Result<()> {
    let [a, b, c, _] = widths.to_le_bytes().map(usize::from);
    if a.max(b).max(c) > 32 {
        return Err("Invalid YCD delta width".into());
    }
    let chunks = count.div_ceil(64);
    for (i, chunk) in keys.chunks_mut(64).enumerate() {
        let mut pos = chunks * (a + b) + bits(data, i * a, a)? as usize;
        let mut value = bits(data, chunks * a + i * b, b)? as i64;
        let mut step = 0i64;
        chunk[0][slot] = value as f32 * scale + bias;
        for key in &mut chunk[1..] {
            let mut diff = bits(data, pos, c)? as i64;
            pos += c;
            while bits(data, pos, 1)? == 0 {
                pos += 1;
                diff += 1i64 << c;
                if diff > u32::MAX as i64 {
                    return Err("Invalid YCD delta".into());
                }
            }
            pos += 1;
            if diff != 0 {
                if bits(data, pos, 1)? != 0 {
                    diff = -diff;
                }
                pos += 1;
            }
            step += diff;
            value += step;
            key[slot] = value as f32 * scale + bias;
        }
    }
    Ok(())
}
