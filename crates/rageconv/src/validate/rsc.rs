//! Port of rageconv/validate/rsc.py: independent GTA VI (RPF9 resource) container reader for validation.
//!
//! Shares no code with the converter's container module. Stored layout: [optional 16 zero bytes] then N zlib
//! streams, one per page, separated by zero padding; CPU pages first; page map at CPU +0x08.
//!
//! Decompression: `flate2` decodes the streams. Python reports zlib's own error text for corrupt streams
//! (`zlib.error: Error -3 while decompressing data: <msg>`), which flate2 does not provide, so a corrupt stream
//! is re-decoded by `zlib_error`, a port of zlib's inflate checks, to recover the message.

pub const CPU: u64 = 0x5000_0000;
pub const GPU: u64 = 0x6000_0000;

#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    pub offset: usize,
    pub stored: usize,
    pub inflated: usize,
    pub header: u16,
}

#[derive(Clone, Debug)]
pub struct Container {
    pub prefix: bool,
    pub streams: Vec<Stream>,
    pub cpu_pages: usize,
    pub gpu_pages: usize,
    pub v: Vec<u8>,
    pub p: Vec<u8>,
    pub page_sizes: Vec<usize>,
    /// (severity, code, message)
    pub issues: Vec<(String, String, String)>,
}

/// `rsc.ContainerError`.
#[derive(Clone, Debug, PartialEq)]
pub struct ContainerError(pub String);

enum Inflated {
    Done(Vec<u8>, usize),
    Truncated,
    Error(String),
}

/// zlib-stream decode of `data` (Python: `zlib.decompressobj().decompress(data)` + `eof` + `unused_data`).
fn inflate(data: &[u8]) -> Inflated {
    use flate2::{Decompress, FlushDecompress, Status};
    let mut d = Decompress::new(true);
    let mut out: Vec<u8> = Vec::with_capacity(data.len().saturating_mul(4).min(1 << 26).max(1024));
    loop {
        let before_in = d.total_in() as usize;
        let before_out = d.total_out() as usize;
        if out.capacity() - out.len() < 1 << 16 {
            out.reserve(out.capacity().max(1 << 16));
        }
        let res = d.decompress_vec(&data[before_in..], &mut out, FlushDecompress::None);
        match res {
            Ok(Status::StreamEnd) => return Inflated::Done(out, d.total_in() as usize),
            Ok(_) => {
                let progressed =
                    d.total_in() as usize != before_in || d.total_out() as usize != before_out;
                if d.total_in() as usize >= data.len() && !progressed {
                    return Inflated::Truncated;
                }
                if !progressed && out.len() < out.capacity() {
                    return Inflated::Truncated;
                }
            }
            Err(_) => {
                return match zlib_error(data) {
                    Some(msg) => Inflated::Error(msg),
                    None => Inflated::Error("Error -3 while decompressing data".into()),
                }
            }
        }
    }
}

fn hexs(b: &[u8]) -> String {
    b.iter().map(|x| format!("{:02x}", x)).collect()
}

fn issue(issues: &mut Vec<(String, String, String)>, sev: &str, code: &str, msg: String) {
    issues.push((sev.into(), code.into(), msg));
}

type Found = (usize, usize, Vec<u8>, u16);

fn streams(data: &[u8], start: usize, issues: &mut Vec<(String, String, String)>) -> Vec<Found> {
    let n = data.len();
    let mut i = start;
    let mut out = vec![];
    while i < n {
        while i < n && data[i] == 0 {
            i += 1;
        }
        if i >= n {
            break;
        }
        if n - i < 2 {
            issue(
                issues,
                "error",
                "container.trailing",
                format!("trailing non-zero byte at 0x{:X}", i),
            );
            break;
        }
        let (cmf, flg) = (data[i], data[i + 1]);
        let hdr = ((cmf as u16) << 8) | flg as u16;
        if cmf != 0x78 || hdr % 31 != 0 {
            issue(
                issues,
                "error",
                "container.zlib_header",
                format!(
                    "no zlib header at 0x{:X} ({})",
                    i,
                    hexs(&data[i..(i + 2).min(n)])
                ),
            );
            break;
        }
        match inflate(&data[i..]) {
            Inflated::Error(e) => {
                issue(
                    issues,
                    "error",
                    "container.zlib_data",
                    format!("stream at 0x{:X}: {}", i, e),
                );
                break;
            }
            Inflated::Truncated => {
                issue(
                    issues,
                    "error",
                    "container.zlib_truncated",
                    format!("stream at 0x{:X} is truncated", i),
                );
                break;
            }
            Inflated::Done(raw, used) => {
                out.push((i, used, raw, hdr));
                i += used;
            }
        }
    }
    out
}

fn u64_at(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

/// Validate the split buffers independently of the writer and without synthetic stream metadata.
pub(crate) fn from_parts(
    v: Vec<u8>, p: Vec<u8>, pages: &(Vec<usize>, Vec<usize>),
) -> Result<Container, ContainerError> {
    let (cpu, gpu) = pages;
    for (sizes, len) in [(cpu, v.len()), (gpu, p.len())] {
        if sizes.iter().any(|n| *n == 0 || *n % 16 != 0)
            || sizes.iter().try_fold(0usize, |s, &n| s.checked_add(n)) != Some(len)
        {
            return Err(ContainerError("Invalid page size or buffer length".into()));
        }
    }
    if cpu.first().copied().unwrap_or(0) < 16 || u64_at(&v, 0) != 0 {
        return Err(ContainerError("Invalid CPU root".into()));
    }
    let map = u64_at(&v, 8).checked_sub(CPU).and_then(|n| usize::try_from(n).ok())
        .and_then(|o| v.get(o..)?.get(..10))
        .ok_or_else(|| ContainerError("Invalid page map pointer".into()))?;
    if usize::from(map[8]) != cpu.len() || usize::from(map[9]) != gpu.len() {
        return Err(ContainerError("Page map disagrees with the CPU/GPU split".into()));
    }
    Ok(Container {
        prefix: false, streams: Vec::new(), cpu_pages: cpu.len(), gpu_pages: gpu.len(),
        v, p, page_sizes: [cpu.as_slice(), gpu.as_slice()].concat(), issues: vec![],
    })
}

#[cfg(test)]
#[test]
fn parts_check_the_page_map_and_the_lengths() {
    let mut root = vec![0; 32];
    root[8..16].copy_from_slice(&(CPU + 16).to_le_bytes());
    root[24..26].copy_from_slice(&[1,1]);
    let check = |v, n| from_parts(v, vec![0; 16], &(vec![n], vec![16]));
    assert!(check(root.clone(), 32).is_ok());
    assert!(check(root.clone(), 31).is_err());
    assert!(check(root.clone(), 16).is_err());
    root[25] = 0;
    assert!(check(root.clone(), 32).is_err());
    root[25] = 1;
    root[0] = 1;
    assert!(check(root.clone(), 32).is_err());
    root[0] = 0;
    root[8..16].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(check(root, 32).is_err());
}

/// `rsc.read(data)`.
pub fn read(data: &[u8]) -> Result<Container, ContainerError> {
    let mut issues = vec![];
    let prefix = data.len() >= 16 && data[..16].iter().all(|&b| b == 0);
    let base = if prefix { 16 } else { 0 };
    let found = streams(data, base, &mut issues);
    if found.is_empty() {
        return Err(ContainerError("no zlib streams found".into()));
    }
    for (off, _, raw, _) in &found {
        if raw.len() % 16 != 0 {
            issue(
                &mut issues,
                "error",
                "container.page_size",
                format!("stream at 0x{:X} inflates to {} (not x16)", off, raw.len()),
            );
        }
    }
    let pages: Vec<&Vec<u8>> = found.iter().map(|f| &f.2).collect();
    let (mut cpu_n, mut gpu_n) = (None, 0usize);
    let mut v: Vec<u8> = vec![];
    for k in 1..=pages.len() {
        v.extend_from_slice(pages[k - 1]);
        if v.len() < 16 {
            continue;
        }
        let pm = u64_at(&v, 8);
        if !(CPU <= pm && (pm - CPU) as u128 + 10 <= v.len() as u128) {
            continue;
        }
        let at = (pm - CPU) as usize;
        let (c, g) = (v[at + 8] as usize, v[at + 9] as usize);
        if c == k {
            cpu_n = Some(c);
            gpu_n = g;
            break;
        }
    }
    let cpu_n = match cpu_n {
        None => {
            let pm = if pages[0].len() >= 16 {
                u64_at(pages[0], 8)
            } else {
                0
            };
            issue(
                &mut issues,
                "error",
                "container.page_map",
                format!(
                    "page map pointer 0x{:X} unresolvable or inconsistent with {} streams",
                    pm,
                    pages.len()
                ),
            );
            gpu_n = 0;
            pages.len()
        }
        Some(c) => {
            if c + gpu_n != pages.len() {
                issue(
                    &mut issues,
                    "error",
                    "container.page_count",
                    format!(
                        "page map says {}+{} pages, stored file has {} zlib streams",
                        c,
                        gpu_n,
                        pages.len()
                    ),
                );
            }
            c
        }
    };
    if pages[0].len() < 16 || u64_at(pages[0], 0) != 0 {
        issue(
            &mut issues,
            "error",
            "container.root0",
            "CPU +0x00 is not zero".into(),
        );
    }
    let n = pages.len();
    let v: Vec<u8> = pages[..cpu_n.min(n)]
        .iter()
        .flat_map(|p| p.iter().copied())
        .collect();
    let p: Vec<u8> = pages[cpu_n.min(n)..(cpu_n + gpu_n).min(n)]
        .iter()
        .flat_map(|p| p.iter().copied())
        .collect();
    let st = found
        .iter()
        .map(|(o, u, r, h)| Stream {
            offset: *o,
            stored: *u,
            inflated: r.len(),
            header: *h,
        })
        .collect();
    let page_sizes = found.iter().map(|f| f.2.len()).collect();
    Ok(Container {
        prefix,
        streams: st,
        cpu_pages: cpu_n,
        gpu_pages: gpu_n,
        v,
        p,
        page_sizes,
        issues,
    })
}

// ------------------------------------------------------------------------------------------------------------
// zlib error messages (port of the checks of zlib inflate.c / inftrees.c, decoding bit by bit like puff.c)

struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
    bit: u32,
    nbits: u32,
}

impl<'a> Bits<'a> {
    fn need(&mut self, n: u32) -> Option<u32> {
        while self.nbits < n {
            let b = *self.d.get(self.pos)?;
            self.pos += 1;
            self.bit |= (b as u32) << self.nbits;
            self.nbits += 8;
        }
        let v = self.bit & ((1u64 << n) - 1) as u32;
        self.bit = if n >= 32 { 0 } else { self.bit >> n };
        self.nbits -= n;
        Some(v)
    }
}

struct Huff {
    count: [u16; 16],
    symbol: Vec<u16>,
}

/// inftrees.c acceptance rules: Err(()) for over-subscribed or (disallowed) incomplete sets.
fn build(lens: &[u8], codes: bool) -> Result<Huff, ()> {
    let mut count = [0u16; 16];
    for &l in lens {
        count[l as usize] += 1;
    }
    let max = (1..16).rev().find(|&l| count[l] != 0).unwrap_or(0);
    let mut offs = [0u16; 16];
    for l in 1..15 {
        offs[l + 1] = offs[l] + count[l];
    }
    let mut symbol = vec![0u16; lens.len()];
    for (s, &l) in lens.iter().enumerate() {
        if l != 0 {
            symbol[offs[l as usize] as usize] = s as u16;
            offs[l as usize] += 1;
        }
    }
    if max == 0 {
        return Ok(Huff { count, symbol }); // no symbols: every code is invalid
    }
    let mut left: i32 = 1;
    for l in 1..16 {
        left <<= 1;
        left -= count[l] as i32;
        if left < 0 {
            return Err(());
        }
    }
    if left > 0 && (codes || max != 1) {
        return Err(());
    }
    Ok(Huff { count, symbol })
}

/// Some(symbol), Ok(None) = invalid code, Err = out of input.
fn decode(b: &mut Bits, h: &Huff) -> Result<Option<u16>, ()> {
    let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
    for l in 1..16 {
        code |= b.need(1).ok_or(())? as i32;
        let count = h.count[l] as i32;
        if code - count < first {
            return Ok(Some(h.symbol[(index + (code - first)) as usize]));
        }
        index += count;
        first += count;
        first <<= 1;
        code <<= 1;
    }
    Ok(None)
}

const LBASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEXT: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DBASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DEXT: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

/// The zlib error message Python would raise for this stream (`None` if zlib would not fail).
pub fn zlib_error(data: &[u8]) -> Option<String> {
    let err = |m: &str| Some(format!("Error -3 while decompressing data: {m}"));
    if data.len() < 2 {
        return None;
    }
    if data[1] & 0x20 != 0 {
        return if data.len() >= 6 {
            Some("Error 2 while decompressing data".into())
        } else {
            None
        };
    }
    let mut b = Bits {
        d: &data[2..],
        pos: 0,
        bit: 0,
        nbits: 0,
    };
    let mut out: u64 = 0;
    let mut a = 1u32;
    let mut s2 = 0u32;
    let mut hist: Vec<u8> = vec![];
    macro_rules! get {
        ($n:expr) => {
            match b.need($n) {
                Some(v) => v,
                None => return None,
            }
        };
    }
    loop {
        let last = get!(1);
        let typ = get!(2);
        match typ {
            0 => {
                b.bit = 0;
                b.nbits = 0;
                let len = get!(16);
                let nlen = get!(16);
                if len != (nlen ^ 0xFFFF) {
                    return err("invalid stored block lengths");
                }
                for _ in 0..len {
                    let c = get!(8) as u8;
                    hist.push(c);
                    a = (a + c as u32) % 65521;
                    s2 = (s2 + a) % 65521;
                    out += 1;
                }
            }
            1 | 2 => {
                let (lit, dist) = if typ == 1 {
                    let mut l = [0u8; 288];
                    for (i, x) in l.iter_mut().enumerate() {
                        *x = if i < 144 {
                            8
                        } else if i < 256 {
                            9
                        } else if i < 280 {
                            7
                        } else {
                            8
                        };
                    }
                    (build(&l, false).unwrap(), build(&[5u8; 32], false).unwrap())
                } else {
                    let nlen = get!(5) as usize + 257;
                    let ndist = get!(5) as usize + 1;
                    let ncode = get!(4) as usize + 4;
                    if nlen > 286 || ndist > 30 {
                        return err("too many length or distance symbols");
                    }
                    const ORDER: [usize; 19] = [
                        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
                    ];
                    let mut cl = [0u8; 19];
                    for &o in ORDER.iter().take(ncode) {
                        cl[o] = get!(3) as u8;
                    }
                    let Ok(lencode) = build(&cl, true) else {
                        return err("invalid code lengths set");
                    };
                    let mut lens = vec![0u8; nlen + ndist];
                    let mut have = 0usize;
                    while have < nlen + ndist {
                        let sym = match decode(&mut b, &lencode) {
                            Err(()) => return None,
                            Ok(None) => return err("invalid code lengths set"),
                            Ok(Some(s)) => s,
                        };
                        if sym < 16 {
                            lens[have] = sym as u8;
                            have += 1;
                        } else {
                            let (val, copy) = match sym {
                                16 => {
                                    if have == 0 {
                                        return err("invalid bit length repeat");
                                    }
                                    (lens[have - 1], 3 + get!(2) as usize)
                                }
                                17 => (0, 3 + get!(3) as usize),
                                _ => (0, 11 + get!(7) as usize),
                            };
                            if have + copy > nlen + ndist {
                                return err("invalid bit length repeat");
                            }
                            for _ in 0..copy {
                                lens[have] = val;
                                have += 1;
                            }
                        }
                    }
                    if lens[256] == 0 {
                        return err("invalid code -- missing end-of-block");
                    }
                    let Ok(l) = build(&lens[..nlen], false) else {
                        return err("invalid literal/lengths set");
                    };
                    let Ok(d) = build(&lens[nlen..], false) else {
                        return err("invalid distances set");
                    };
                    (l, d)
                };
                loop {
                    let sym = match decode(&mut b, &lit) {
                        Err(()) => return None,
                        Ok(None) => return err("invalid literal/length code"),
                        Ok(Some(s)) => s as usize,
                    };
                    if sym < 256 {
                        hist.push(sym as u8);
                        a = (a + sym as u32) % 65521;
                        s2 = (s2 + a) % 65521;
                        out += 1;
                    } else if sym == 256 {
                        break;
                    } else {
                        let si = sym - 257;
                        if si >= 29 {
                            return err("invalid literal/length code");
                        }
                        let len = LBASE[si] as usize + get!(LEXT[si] as u32) as usize;
                        let ds = match decode(&mut b, &dist) {
                            Err(()) => return None,
                            Ok(None) => return err("invalid distance code"),
                            Ok(Some(s)) => s as usize,
                        };
                        if ds >= 30 {
                            return err("invalid distance code");
                        }
                        let d = DBASE[ds] as usize + get!(DEXT[ds] as u32) as usize;
                        if d as u64 > out {
                            return err("invalid distance too far back");
                        }
                        for _ in 0..len {
                            let c = hist[hist.len() - d];
                            hist.push(c);
                            a = (a + c as u32) % 65521;
                            s2 = (s2 + a) % 65521;
                            out += 1;
                        }
                    }
                }
            }
            _ => return err("invalid block type"),
        }
        if last == 1 {
            break;
        }
    }
    b.bit = 0;
    b.nbits = 0;
    let mut chk = 0u32;
    for _ in 0..4 {
        chk = (chk << 8) | get!(8);
    }
    if chk != ((s2 << 16) | a) {
        return err("incorrect data check");
    }
    None
}
