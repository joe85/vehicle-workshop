//! Port the six mono GTA V engine tracks without resampling or mixing.
//! Convert the PCM tracks to aligned mono XMA2 with VI packet and grain indices.
use super::*;
pub(super) const TRACKS: [&str; 6] = [
    "engine_idle",
    "engine_accel",
    "engine_decel",
    "exhaust_idle",
    "exhaust_accel",
    "exhaust_decel",
];
type Chunks = BTreeMap<u8, Vec<u8>>;

// The optional AWC 0x20 table uses a source WAV path for these engine
// and exhaust tracks. This is the unfinalized Jenkins accumulator before
// the bank stem, inferred from stock 1.0.2.1 tracks. The original common
// directory is unknown. Do not apply this to start_up or shut_down.
fn engine_wave_hash(member: &str, track: &str) -> u32 {
    const ENGINE_PREFIX: u32 = 0x11a4_e0f2;
    let path = format!("{member}/{track}.wav").to_ascii_lowercase();
    rageconv::hashes::joaat_bytes_seeded(path.as_bytes(), ENGINE_PREFIX)
}

#[test]
fn stock_engine_wave_hashes() {
    for (member, track, expected) in [
        ("drafter", "engine_idle", 0x03efe26a),
        ("drafter", "engine_accel", 0x8229fcb4),
        ("drafter", "engine_decel", 0x7859ef5f),
        ("drafter", "exhaust_idle", 0xcf7aca6b),
        ("drafter", "exhaust_accel", 0xc35229e2),
        ("drafter", "exhaust_decel", 0x4c99562c),
        ("xls", "engine_idle", 0x2da3de0d),
        ("xls", "engine_accel", 0x3aae25db),
        ("xls", "engine_decel", 0x15e40b41),
        ("xls", "exhaust_idle", 0xa8da84be),
        ("xls", "exhaust_accel", 0x27416b66),
        ("xls", "exhaust_decel", 0x6829b3e4),
        ("cliffhanger", "engine_idle_01", 0x1a338a94),
        ("cliffhanger", "exhaust_idle_01", 0xe1dbab77),
        ("schutzen", "engine_idle_00", 0x1ff7f29d),
        ("schutzen", "exhaust_idle_00", 0x55af6bf6),
    ] {
        assert_eq!(
            engine_wave_hash(member, track),
            expected,
            "{member}/{track}"
        );
    }
}

type Tags<'a> = BTreeMap<u8, &'a [u8]>;
pub(super) fn samples<'a>(tags: &Tags<'a>) -> Option<(usize, &'a [u8])> {
    let fmt = *tags.get(&0xfa)?;
    if fmt.len() != 24 || fmt[19] != 0 {
        return None;
    }
    let frames = u(fmt, 0) as usize;
    let rate = u16at(fmt, 8);
    if !(8000..=48000).contains(&rate) || !(1024..=rate * 60).contains(&frames) {
        return None;
    }
    let pcm = tags.get(&0x55)?.get(..frames * 2)?;
    Some((rate, pcm))
}
fn convert(tags: Tags<'_>) -> Option<Chunks> {
    let (rate, pcm) = samples(&tags)?;
    let fmt = tags[&0xfa];
    let frames = pcm.len() / 2;
    let mut out = Chunks::new();
    let mut info = vec![0; 32];
    info[..12].copy_from_slice(&fmt[..12]);
    let encoded = xma::encode(pcm, rate)?;
    let seek = encoded.seek;
    put(&mut info, 0, encoded.samples);
    put(&mut info, 12, frames as u32);
    let blocks = u16::try_from(frames.div_ceil(128)).ok()?;
    info[18..20].copy_from_slice(&blocks.to_le_bytes());
    info[28] = 5;
    info[29] = 1;
    // The first peak is in the format, the others are in the peak chunk.
    let mut peaks = Vec::new();
    for block in pcm.chunks(8192) {
        let peak = block
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs())
            .max()?;
        peaks.extend(peak.saturating_mul(2).to_le_bytes());
    }
    info[26..28].copy_from_slice(&peaks[..2]);
    peaks.truncate(pcm.len() / 8192 * 2);
    if peaks.len() > 2 {
        out.insert(0x36, peaks[2..].to_vec());
    }
    out.insert(0x76, info);
    out.insert(0x55, encoded.data);
    out.insert(0xa3, seek.iter().flat_map(|n| n.to_le_bytes()).collect());
    let g = *tags.get(&0x5a)?;
    let n = g.len().checked_sub(4)? / 12;
    if n * 12 + 4 != g.len() || !(2..=8192).contains(&n) {
        return None;
    }
    let mut grains = 12345678u32.to_le_bytes().to_vec();
    let mut prev = None;
    for (idx, row) in g[..n * 12].chunks_exact(12).enumerate() {
        let start = u(row, 0);
        let freq = f32::from_bits(u(row, 4));
        if start >= frames as u32
            || prev.is_some_and(|p| p >= start)
            || !(0.1..=500.0).contains(&freq)
        {
            return None;
        }
        prev = Some(start);
        grains.extend_from_slice(&row[..8]);
        // VI grain windows use the packet covering start + 256 and
        // extend through the next grain's decoder lookahead, exclusive.
        let lo = seek.partition_point(|&p| p <= start + 256).checked_sub(1)?;
        let hi = if idx + 1 == n {
            seek.len()
        } else {
            let next = u(g, (idx + 1) * 12);
            if next <= start || next >= frames as u32 {
                return None;
            }
            seek.partition_point(|&p| p <= next + 896)
        };
        grains.extend(seek[lo].to_le_bytes());
        grains.extend((lo as u16).to_le_bytes());
        grains.extend((hi as u16).to_le_bytes());
        grains.extend_from_slice(&row[8..]);
    }
    let ratio = f32::from_bits(u(g, n * 12));
    if !(0.01..=1.0).contains(&ratio) {
        return None;
    }
    grains.extend_from_slice(&g[n * 12..]);
    out.insert(0x5a, grains);
    let l = tags.get(&0xd9)?;
    if l.len() < 4 || u(l, 0) > 128 {
        return None;
    }
    let mut pos = 4;
    for _ in 0..u(l, 0) {
        let header = l.get(pos..pos + 12)?;
        let len = u(header, 4) as usize;
        if len == 0 || len > n {
            return None;
        }
        pos += 12;
        let indices = l.get(pos..pos + len * 4)?;
        if indices.chunks_exact(4).any(|r| u(r, 0) as usize >= n) {
            return None;
        }
        pos += len * 4;
    }
    if pos != l.len() {
        return None;
    }
    if pos > 4 {
        out.insert(0xd9, l.to_vec());
    }
    Some(out)
}

pub(super) fn read(data: &[u8]) -> Option<BTreeMap<&'static str, Tags<'_>>> {
    if data.get(..8)? != b"ADAT\x01\0\x01\xff" {
        return None;
    }
    let count = u(data.get(..16)?, 8) as usize;
    if !(1..=1024).contains(&count) {
        return None;
    }
    let base = 16 + 2 * count;
    let desc = base + 4 * count;
    let limit = u(data, 12) as usize;
    if limit > data.len() || limit < desc {
        return None;
    }
    let mut tracks = BTreeMap::new();
    let mut spans = Vec::new();
    for i in 0..count {
        let entry = u(data, base + i * 4);
        let id = entry & 0x1fffffff;
        let Some(&name) = TRACKS.iter().find(|n| j(n) & 0x1fffffff == id) else {
            continue;
        };
        let first = desc + u16at(data, 16 + i * 2) * 8;
        let mut tags = BTreeMap::new();
        for tag in data[..limit]
            .get(first..first + (entry >> 29) as usize * 8)?
            .chunks_exact(8)
        {
            let v = q(tag, 0);
            let at = (v & 0xfffffff) as usize;
            let end = at + ((v >> 28) & 0xfffffff) as usize;
            if at < limit || spans.iter().any(|&(lo, hi)| lo < end && at < hi) {
                return None;
            }
            spans.push((at, end));
            if tags.insert(tag[7], data.get(at..end)?).is_some() {
                return None;
            }
        }
        if tracks.insert(name, tags).is_some() {
            return None;
        }
    }
    Some(tracks)
}
type Tracks = BTreeMap<u32, (u32, Chunks)>;
pub(super) fn encode(data: &[u8], member: &str, prefix: &str) -> Option<Tracks> {
    let mut tracks = Tracks::new();
    for (name, tags) in read(data)? {
        let track = format!("{prefix}{name}");
        let id = j(&track) & 0x1fff_ffff;
        if tracks
            .insert(id, (engine_wave_hash(member, &track), convert(tags)?))
            .is_some()
        {
            return None;
        }
    }
    (tracks.len() == TRACKS.len()).then_some(tracks)
}
pub(super) fn bank(data: &[u8], member: &str) -> Option<Vec<u8>> {
    serialize(&encode(data, member, "")?)
}
pub(super) fn serialize(tracks: &Tracks) -> Option<Vec<u8>> {
    if tracks.is_empty() || tracks.len() > 1024 {
        return None;
    }
    let mut bytes = b"ADAT\x01\0\x21\xff".to_vec();
    let chunks = tracks.values().map(|(_, t)| t.len()).sum::<usize>();
    let head = 20 + 10 * tracks.len() + 8 * chunks;
    bytes.extend((tracks.len() as u32).to_le_bytes());
    bytes.extend((head as u32).to_le_bytes());
    let mut index = 0u16;
    for (_, t) in tracks.values() {
        bytes.extend(index.to_le_bytes());
        index += t.len() as u16;
    }
    bytes.extend(0x0427d11cu32.to_le_bytes());
    for (extra, _) in tracks.values() {
        bytes.extend(extra.to_le_bytes());
    }
    for (id, (_, t)) in tracks {
        bytes.extend((id | ((t.len() as u32) << 29)).to_le_bytes());
    }
    let first = bytes.len();
    bytes.resize(head, 0);
    // Put all descriptors first, then metadata and finally aligned audio.
    for audio in [false, true] {
        let mut at = first;
        for (_, t) in tracks.values() {
            for (&tag, chunk) in t {
                if audio == (tag == 0x55) {
                    let offset = bytes.len().next_multiple_of(if audio { 2048 } else { 4 });
                    bytes.resize(offset, 0);
                    set(
                        &mut bytes,
                        at,
                        ((tag as u64) << 56) | ((chunk.len() as u64) << 28) | offset as u64,
                    );
                    bytes.extend(chunk);
                }
                at += 8;
            }
        }
    }
    bytes.resize(bytes.len().next_multiple_of(2048), 0);
    Some(bytes)
}
