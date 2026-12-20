//! Port of rageconv/container/rsc8.py: GTA VI (Xbox Series, RPF9) resource container.
//!
//! Stored form = optional 16 zero bytes, then one zlib stream per page (CPU pages first), each stream 16-byte
//! aligned. zlib output of this port may differ from Python's zlib byte for byte; the inflated pages are the same.
use flate2::{write::ZlibEncoder, Compression};
use std::io::{Read, Write};

pub const CPU_BASE: u64 = 0x5000_0000;
pub const GPU_BASE: u64 = 0x6000_0000;

#[derive(Clone, Debug, Default)]
pub struct Rsc8 {
    pub cpu_pages: Vec<Vec<u8>>,
    pub gpu_pages: Vec<Vec<u8>>,
    pub prefix: bool,
    pub stored_offsets: Vec<usize>,
    pub stored_lengths: Vec<usize>,
    pub trailing: Vec<u8>,
    pub stored_pages: Vec<usize>,
}

/// One zlib stream at `data[i..]`: (stored length, inflated bytes); None when it is truncated.
fn inflate_stream(data: &[u8]) -> Result<(usize, Vec<u8>), String> {
    let mut d = flate2::bufread::ZlibDecoder::new(data);
    let mut out = Vec::new();
    d.read_to_end(&mut out).map_err(|e| format!("zlib: {e}"))?;
    Ok((d.total_in() as usize, out))
}

/// (offset, stored_len, inflated) of consecutive zlib streams, skipping zero padding.
fn scan_streams(data: &[u8], start: usize) -> Result<Vec<(usize, usize, Vec<u8>)>, String> {
    let mut out = vec![];
    let mut i = start;
    let n = data.len();
    while i < n {
        while i < n && data[i] == 0 {
            i += 1;
        }
        if i + 2 >= n {
            break;
        }
        if data[i] != 0x78 || ((data[i] as u32) << 8 | data[i + 1] as u32) % 31 != 0 {
            if i > start {
                return Ok(out);
            }
            return Err(format!("expected zlib header at 0x{:X}, got {:02x}{:02x}", i, data[i], data[i + 1]));
        }
        let (used, raw) = inflate_stream(&data[i..]).map_err(|_| format!("truncated zlib stream at 0x{i:X}"))?;
        out.push((i, used, raw));
        i += used;
    }
    Ok(out)
}

impl Rsc8 {
    pub fn new(cpu_pages: Vec<Vec<u8>>, gpu_pages: Vec<Vec<u8>>, prefix: bool) -> Rsc8 {
        Rsc8 { cpu_pages, gpu_pages, prefix, ..Default::default() }
    }

    pub fn virtual_(&self) -> Vec<u8> {
        self.cpu_pages.concat()
    }

    pub fn physical(&self) -> Vec<u8> {
        self.gpu_pages.concat()
    }

    pub fn page_counts(cpu: &[u8]) -> Result<(usize, usize), String> {
        if cpu.len() < 16 {
            return Err("unpack requires a buffer of 8 bytes".into());
        }
        let pm = u64::from_le_bytes(cpu[8..16].try_into().unwrap());
        if !(CPU_BASE <= pm && pm < CPU_BASE + cpu.len() as u64) {
            return Err(format!("page map pointer 0x{pm:X} outside CPU part"));
        }
        let o = (pm - CPU_BASE) as usize;
        if o + 9 >= cpu.len() {
            return Err("index out of range".into());
        }
        Ok((cpu[o + 8] as usize, cpu[o + 9] as usize))
    }

    pub fn parse(data: &[u8]) -> Result<Rsc8, String> {
        Self::parse_opts(data, false)
    }

    pub fn parse_opts(data: &[u8], allow_stored_tail: bool) -> Result<Rsc8, String> {
        let prefix = data.len() >= 16 && data[..16].iter().all(|&b| b == 0);
        let streams = scan_streams(data, if prefix { 16 } else { 0 })?;
        if streams.is_empty() {
            return Err("no zlib streams".into());
        }
        let pages: Vec<&Vec<u8>> = streams.iter().map(|s| &s.2).collect();
        for ncpu in 1..=pages.len() {
            let cpu: Vec<u8> = pages[..ncpu].iter().flat_map(|p| p.iter().copied()).collect();
            let Ok((c, g)) = Self::page_counts(&cpu) else { continue };
            if c == ncpu && c + g <= pages.len() {
                if c + g < pages.len() {
                    return Err(format!("{} streams but page map says {}+{}", pages.len(), c, g));
                }
                let (o, u, _) = &streams[streams.len() - 1];
                let tail = &data[o + u..];
                let trailing = if tail.iter().any(|&b| b != 0) { tail.to_vec() } else { vec![] };
                return Ok(Rsc8 {
                    cpu_pages: pages[..c].iter().map(|p| p.to_vec()).collect(),
                    gpu_pages: pages[c..].iter().map(|p| p.to_vec()).collect(),
                    prefix,
                    stored_offsets: streams.iter().map(|s| s.0).collect(),
                    stored_lengths: streams.iter().map(|s| s.1).collect(),
                    trailing,
                    stored_pages: vec![],
                });
            }
        }
        if allow_stored_tail {
            for ncpu in 1..=pages.len() + 1 {
                let cpu: Vec<u8> = pages[..ncpu.min(pages.len())].iter().flat_map(|p| p.iter().copied()).collect();
                let Ok((c, g)) = Self::page_counts(&cpu) else { continue };
                let (o, u, _) = &streams[streams.len() - 1];
                let start = (o + u + 15) & !15;
                let tail = if start <= data.len() { &data[start..] } else { &[][..] };
                if c + g == pages.len() + 1 && tail.iter().any(|&b| b != 0) {
                    let mut allp: Vec<Vec<u8>> = pages.iter().map(|p| p.to_vec()).collect();
                    allp.push(tail.to_vec());
                    let mut so: Vec<usize> = streams.iter().map(|s| s.0).collect();
                    so.push(start);
                    let mut sl: Vec<usize> = streams.iter().map(|s| s.1).collect();
                    sl.push(tail.len());
                    let gpu = allp.split_off(c);
                    return Ok(Rsc8 {
                        cpu_pages: allp,
                        gpu_pages: gpu,
                        prefix,
                        stored_offsets: so,
                        stored_lengths: sl,
                        trailing: vec![],
                        stored_pages: vec![pages.len()],
                    });
                }
            }
        }
        Err(format!("cannot match page map to {} streams", pages.len()))
    }

    pub fn serialize(&self, level: u32, prefix: Option<bool>) -> Vec<u8> {
        let mut out = if prefix.unwrap_or(self.prefix) { vec![0u8; 16] } else { vec![] };
        for (i, p) in self.cpu_pages.iter().chain(self.gpu_pages.iter()).enumerate() {
            let pad = (16 - out.len() % 16) % 16;
            out.extend(std::iter::repeat(0u8).take(pad));
            if self.stored_pages.contains(&i) {
                out.extend_from_slice(p);
            } else {
                let mut e = ZlibEncoder::new(Vec::new(), Compression::new(level));
                e.write_all(p).unwrap();
                out.extend_from_slice(&e.finish().unwrap());
            }
        }
        out
    }
}
