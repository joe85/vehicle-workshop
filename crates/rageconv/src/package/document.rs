//! PRD0 append-only editor for the pinned 1.0.2.1 metadata document.
//! Blocks are one-based. Relative pointers encode an offset above 20 index bits.
use super::*;
pub const FLAG: u64 = 1 << 63;
pub fn loc(p: u64) -> (usize, usize) {
    ((p & 0xfffff) as usize, ((p & !FLAG) >> 20) as usize)
}
pub fn u16at(b: &[u8], o: usize) -> usize {
    u16::from_le_bytes(b[o..o + 2].try_into().unwrap()) as usize
}
pub fn u(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
pub fn q(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}
pub fn put(b: &mut [u8], o: usize, x: u32) {
    b[o..o + 4].copy_from_slice(&x.to_le_bytes())
}
pub fn set(b: &mut [u8], o: usize, x: u64) {
    b[o..o + 8].copy_from_slice(&x.to_le_bytes())
}
pub fn words(b: &[u8]) -> Vec<u32> {
    b.chunks_exact(4).map(|v| u(v, 0)).collect()
}
pub fn pack<I: IntoIterator<Item = u32>>(ids: I) -> Vec<u8> {
    ids.into_iter().flat_map(u32::to_le_bytes).collect()
}
pub type Schema = (u32, u32, u64, u32, u16, Vec<[u32; 4]>);
const BASE: u64 = 0x50000000;
const MODEL: u32 = 0xe59aa857;
pub struct Doc {
    root_idx: usize,
    pub data: Vec<u8>,
    pub blocks: Vec<(u32, Vec<u8>)>,
    pub(super) id_snapshot: id_snapshot::IdSnapshot,
    used: usize,
    schemas: Vec<Schema>,
    known: HashSet<u32>,
}
impl Layout {
    /// Only the ordered resource triplet is remapped. Other occurrences of
    /// "name" identify the vehicle itself and must keep its original hash.
    pub(super) fn body_lods(&mut self, lods: LodMap) -> Result<()> {
        if lods == LodMap::DISTINCT {
            return Ok(());
        }
        let mut found = false;
        for (_, _, size, fix) in &mut self.blocks {
            if *size == 24 && fix.len() == 3 && fix.iter().zip(["name_hi", "name_mid", "name"])
                .enumerate().all(|(i, ((at, op), expected))| *at == i * 8 && op == expected) {
                for ((_, op), suffix) in fix.iter_mut().zip(lods.slots()) {
                    *op = format!("name{suffix}");
                }
                found = true;
            }
        }
        if !found {
            return Err("Missing vehicle LOD registry block".into());
        }
        Ok(())
    }
}

impl Doc {
    pub fn stock(data: Vec<u8>) -> Result<Self> {
        if digest(&data) != "717a52e0b179bbf69d17e1f9d8a330000bc6868a20069e616e0f0629a556d83b" {
            return Err("Unsupported GTA VI vehicle metadata".into());
        }
        Self::new(data, 68, 26072480)
    }
    pub fn new(data: Vec<u8>, root_idx: usize, used: usize) -> Result<Self> {
        let bo = (q(&data, 56) - BASE) as usize;
        let so = (q(&data, 40) - BASE) as usize;
        let mut blocks = vec![(0, vec![])];
        for i in 0..u16at(&data, 76) {
            let r = bo + i * 16;
            let at = (q(&data, r + 8) - BASE) as usize;
            blocks.push((
                u(&data, r),
                data[at..at + u(&data, r + 4) as usize].to_vec(),
            ))
        }
        let known = (0..u16at(&data, 72))
            .map(|i| u(&data, so + i * 32))
            .collect();
        Ok(Self {
            data,
            blocks,
            id_snapshot: Default::default(),
            root_idx,
            used,
            schemas: vec![],
            known,
        })
    }
    pub fn rows(&self, t: u32, n: usize) -> impl Iterator<Item = (usize, &[u8])> {
        self.blocks
            .iter()
            .enumerate()
            .filter(move |(_, b)| b.0 == t)
            .flat_map(move |(i, b)| b.1.chunks_exact(n).map(move |r| (i, r)))
    }
    pub fn append(&mut self, i: usize, b: &[u8], align: usize) -> u64 {
        let dst = &mut self.blocks[i].1;
        let start = dst.len().next_multiple_of(align);
        dst.resize(start, 0);
        dst.extend(b);
        (start as u64) << 20 | i as u64
    }
    pub fn array(&self, r: &[u8], o: usize, n: usize) -> &[u8] {
        let len = u(r, o) as usize * n;
        if len == 0 {
            return &[];
        }
        let (i, a) = loc(q(r, o + 8));
        &self.blocks[i].1[a..a + len]
    }
    pub fn ids(&self, r: &[u8], o: usize) -> Vec<u32> {
        words(self.array(r, o, 4))
    }
    pub fn replace(&mut self, r: &mut [u8], o: usize, t: u32, n: usize, align: usize, b: &[u8]) {
        if b.is_empty() {
            r[o..o + 16].fill(0);
            return;
        }
        let p = q(r, o + 8);
        let (mut i, _) = loc(p);
        if self.blocks[i].0 != t {
            i = self.blocks.iter().position(|a| a.0 == t).unwrap()
        }
        let v = self.append(i, b, align) | (p & FLAG);
        put(r, o, (b.len() / n) as u32);
        put(r, o + 4, u(r, o));
        set(r, o + 8, v)
    }
    pub fn root(&mut self, refs: &[u64]) {
        let n = u(&self.blocks[self.root_idx].1, 40);
        let (v, a) = loc(q(&self.blocks[self.root_idx].1, 48));
        assert_eq!(a, 0);
        assert_eq!(self.blocks[v].1.len(), n as usize * 8);
        for &p in refs {
            self.blocks[v].1.extend(p.to_le_bytes())
        }
        for o in [40, 44] {
            put(&mut self.blocks[self.root_idx].1, o, n + refs.len() as u32)
        }
    }
    pub fn model_layouts(&self) -> HashSet<(u32, u32)> {
        self.rows(MODEL, 1152)
            .map(|(_, row)| (u(row, 560), u(row, 256)))
            .collect()
    }
    pub fn model(&self, name: &str) -> Option<(usize, &[u8])> {
        self.rows(MODEL, 1152).find(|(_, r)| {
            let (i, a) = loc(q(r, 8));
            let b = &self.blocks[i].1[a..];
            b.get(..name.len()).is_some_and(|s| s.eq_ignore_ascii_case(name.as_bytes()))
                && b.get(name.len()) == Some(&0)
        })
    }
    fn model_mut(&mut self, name: &str) -> Result<&mut [u8]> {
        let (i, row) = self.model(name).ok_or("Missing registered model")?;
        let key = q(row, 8);
        self.blocks[i]
            .1
            .chunks_exact_mut(1152)
            .find(|r| q(r, 8) == key)
            .ok_or_else(|| "Missing model record".into())
    }
    // The clip carries the source's animated joints. Copying a stock hardtop's
    // affected-window array to multiple imports crashes 1.0.2.1 at startup,
    // even with separate backing storage. Clear the full array descriptor.
    pub fn set_convertible(&mut self, name: &str, dictionary: &str) -> Result<()> {
        let row = self.model_mut(name)?;
        put(row, 196, j(dictionary));
        put(row, 200, j("roof"));
        row[208..224].fill(0);
        Ok(())
    }
    // Zero-based bits in the 1.0.2.1 model Flags field. Edit only the
    // registered car, never its donor or the shared prop set definitions.
    pub fn set_car_flags(&mut self, name: &str, fixed_roof: bool) -> Result<()> {
        const FLAGS: usize = 532;
        const HAS_NO_ROOF: usize = 58;
        const HAS_INTERIOR_EXTRAS: usize = 92;
        let row = self.model_mut(name)?;
        row[FLAGS + HAS_INTERIOR_EXTRAS / 8] &= !(1 << (HAS_INTERIOR_EXTRAS % 8));
        if fixed_roof {
            row[FLAGS + HAS_NO_ROOF / 8] &= !(1 << (HAS_NO_ROOF % 8));
        }
        Ok(())
    }
    pub fn insert(&mut self, template: &str, name: &str, private: bool) -> Result<()> {
        if self.model(name).is_some() {
            return Err(format!("Duplicate model {name}").into());
        }
        let (i, r) = self.model(template).ok_or("Missing template")?;
        let mut r = r.to_vec();
        let p = self.append(loc(q(&r, 8)).0, format!("{name}\0").as_bytes(), 1);
        set(&mut r, 8, p);
        if template == "rhino" && u(&r, 252) == 0 {
            put(&mut r, 252, j("rhino"))
        }
        let mut spans: BTreeMap<usize, Vec<(usize, usize, usize)>> = BTreeMap::new();
        for o in [64, 80, 96, 128, 144] {
            let (b, start) = loc(q(&r, o + 8));
            let n = u(&r, o + 4) as usize;
            if b != 0 && n > 0 {
                spans.entry(b).or_default().push((o, start, start + 4 * n))
            }
        }
        let mut found = false;
        for (b, items) in spans {
            let lo = items.iter().map(|v| v.1).min().unwrap();
            let hi = items.iter().map(|v| v.2).max().unwrap();
            let mut a = self.blocks[b].1[lo..hi].to_vec();
            for &(o, start, _) in &items {
                if o != 64 {
                    continue;
                }
                for k in 0..u(&r, o) as usize {
                    let at = start - lo + k * 4;
                    if u(&a, at) == j(&format!("{template}/vehicleinfostr")) {
                        put(&mut a, at, j(&format!("{name}_vehicleinfostr")));
                        found = true
                    } else if private && u(&a, at) == j(&format!("{template}/handlinginfo")) {
                        put(&mut a, at, j(&format!("{name}_handlinginfo")))
                    }
                }
            }
            let p = self.append(b, &a, 4);
            for (o, start, _) in items {
                let flag = q(&r, o + 8) & FLAG;
                set(&mut r, o + 8, (p + (((start - lo) as u64) << 20)) | flag)
            }
        }
        if !found {
            return Err("Missing vehicle identity dependency".into());
        }
        if private {
            put(&mut r, 172, j(name))
        }
        let p = self.append(i, &r, 16);
        self.root(&[p]);
        Ok(())
    }
    pub fn schemas_from(&mut self, defs: &[Schema]) {
        for s in defs {
            if self.known.insert(s.0) {
                self.schemas.push(s.clone())
            }
        }
    }
    /// A layout copied between private identities may introduce a record
    /// type that the receiving file has never used. Keep schema data local.
    pub(super) fn import_schema(&mut self, source: &Doc, ty: u32, size: u32) -> Result<()> {
        let find = |b: &[u8]| {
            let start = (q(b, 40) - BASE) as usize;
            (0..u16at(b, 72))
                .map(|i| start + i * 32)
                .find(|&at| u(b, at) == ty)
        };
        let b = &source.data;
        let at = find(b).ok_or("Missing wrap schema")?;
        if u(b, at + 24) != size {
            return Err("Incompatible wrap schema".into());
        }
        if let Some(r) = find(&self.data) {
            if u(&self.data, r + 4) != u(b, at + 4) || u(&self.data, r + 24) != size {
                return Err("Conflicting wrap schema".into());
            }
            return Ok(());
        }
        let fields = q(b, at + 16).checked_sub(BASE).ok_or("Missing schema fields")? as usize;
        let count = u16at(b, at + 30);
        let data = b.get(fields..fields + 16 * count).ok_or("Truncated schema fields")?;
        let rows = data.chunks_exact(16)
            .map(|field| std::array::from_fn(|i| u(field, 4 * i)))
            .collect();
        self.schemas_from(&[(
            ty, u(b, at + 4), q(b, at + 8), size, u16at(b, at + 28) as u16, rows,
        )]);
        Ok(())
    }
    pub fn registry(
        &mut self,
        d: &Layout,
        name: &str,
        raw: &[u8],
        lamps: &lights::Lamps,
    ) -> Result<()> {
        let base = self.blocks.len() - 1;
        for (t, o, len, fix) in &d.blocks {
            let mut b = raw[*o..o + len].to_vec();
            for (at, op) in fix {
                let p = if let Some(s) = op.strip_prefix("name") {
                    h(&format!("{name}{s}"))
                } else {
                    let n = op
                        .trim_start_matches(char::is_alphabetic)
                        .parse::<usize>()
                        .unwrap();
                    (base + n) as u64 | if op.starts_with("flag") { FLAG } else { 0 }
                };
                set(&mut b, *at, p)
            }
            self.blocks.push((*t, b))
        }
        if !lamps.positions.is_empty() {
            let road = d.group.starts_with("cars_") || matches!(d.group.as_str(), "trucks" | "motorbikes");
            lights::place(&mut self.blocks, base, lamps, road)?;
        }
        for s in &d.structs {
            if self.known.insert(s.0) {
                self.schemas.push(s.clone())
            }
        }
        self.root(&d.refs.map(|i| (base + i) as u64));
        Ok(())
    }
    // For edits of existing private records where even page padding must
    // remain unchanged. The table and block sizes are those read by new().
    pub(super) fn write_fixed_blocks(&mut self, indices: &[usize]) -> Result<()> {
        let table = (q(&self.data, 56) - BASE) as usize;
        for &i in indices {
            if i == 0 || i > u16at(&self.data, 76) {
                return Err("Unknown private block".into());
            }
            let row = table + 16 * (i - 1);
            let (tag, bytes) = &self.blocks[i];
            if *tag != u(&self.data, row) || bytes.len() != u(&self.data, row + 4) as usize {
                return Err("Resized private block".into());
            }
            let at = (q(&self.data, row + 8) - BASE) as usize;
            self.data[at..at + bytes.len()].copy_from_slice(bytes);
        }
        Ok(())
    }

    // Relocate only resized blocks. The root and block numbers remain stable.
    pub fn flush(&mut self) {
        // Release the registration scratch space before growing the serialized image.
        self.id_snapshot = Default::default();
        let img = &mut self.data;
        let mut end = self.used;
        let mut alloc = |n: usize| {
            let at = end.next_multiple_of(16);
            end = at + n;
            at
        };
        let mut bo = (q(img, 56) - BASE) as usize;
        let nb = u16at(img, 76);
        let mut rows = vec![];
        for (i, (t, b)) in self.blocks.iter().skip(1).enumerate() {
            let r = bo + 16 * i;
            let mut at = None;
            if i < nb {
                let old = (q(img, r + 8) - BASE) as usize;
                let size = u(img, r + 4) as usize;
                if size == b.len() {
                    at = Some(old)
                } else {
                    img[old..old + size].fill(0)
                }
            }
            let at = at.unwrap_or_else(|| alloc(b.len()));
            if at + b.len() > img.len() {
                img.resize(at + b.len(), 0)
            }
            img[at..at + b.len()].copy_from_slice(b);
            rows.extend(t.to_le_bytes());
            rows.extend((b.len() as u32).to_le_bytes());
            rows.extend((BASE + at as u64).to_le_bytes())
        }
        if nb + 1 != self.blocks.len() {
            img[bo..bo + 16 * nb].fill(0);
            bo = alloc(rows.len());
            set(img, 56, BASE + bo as u64);
            img[76..78].copy_from_slice(&((self.blocks.len() - 1) as u16).to_le_bytes());
            if bo + rows.len() > img.len() {
                img.resize(bo + rows.len(), 0)
            }
        }
        img[bo..bo + rows.len()].copy_from_slice(&rows);
        if !self.schemas.is_empty() {
            let old = (q(img, 40) - BASE) as usize;
            let ns = u16at(img, 72);
            let count = ns + self.schemas.len();
            let so = alloc(32 * count);
            img.resize(img.len().max(so + 32 * count), 0);
            img.copy_within(old..old + 32 * ns, so);
            img[old..old + 32 * ns].fill(0);
            for (k, (t, sig, flags, size, unk, fields)) in self.schemas.drain(..).enumerate() {
                let row = so + 32 * (ns + k);
                let fo = alloc(16 * fields.len());
                let bytes = pack(fields.iter().flatten().copied());
                img.resize(img.len().max(fo + bytes.len()), 0);
                img[fo..fo + bytes.len()].copy_from_slice(&bytes);
                put(img, row, t);
                put(img, row + 4, sig);
                set(img, row + 8, flags);
                set(
                    img,
                    row + 16,
                    if fields.is_empty() {
                        0
                    } else {
                        BASE + fo as u64
                    },
                );
                put(img, row + 24, size);
                put(img, row + 28, unk as u32 | (fields.len() as u32) << 16);
            }
            set(img, 40, BASE + so as u64);
            img[72..74].copy_from_slice(&(count as u16).to_le_bytes())
        }
        let page = (q(img, 8) - BASE) as usize;
        if img.len() % 65536 != 0 {
            img.resize(img.len().next_multiple_of(65536), 0);
            img[page + 8] = 1
        }
        self.used = end;
    }
}

#[test]
fn multiple_animated_cars_clear_inherited_window_lists() -> Result<()> {
    let mut models = vec![0; 1152 * 3];
    let mut names = Vec::new();
    for (row, name) in models
        .chunks_exact_mut(1152)
        .zip(["donor", "ornament", "sunroof"])
    {
        set(row, 8, 1 | (names.len() as u64) << 20);
        names.extend_from_slice(name.as_bytes());
        names.push(0);
        set(row, 208, 3);
        put(row, 216, 0x0004_0004);
    }
    let donor = models[..1152].to_vec();
    let mut doc = Doc {
        data: vec![],
        id_snapshot: Default::default(),
        root_idx: 0,
        used: 0,
        schemas: vec![],
        known: HashSet::new(),
        blocks: vec![
            (0, vec![]),
            (0, names),
            (MODEL, models),
            (257, pack([2, 3, 4, 5])),
        ],
    };
    for name in ["ornament", "sunroof"] {
        doc.set_convertible(name, &format!("va_{name}"))?;
    }
    for name in ["ornament", "sunroof"] {
        let row = doc.model(name).unwrap().1;
        assert_eq!(u(row, 196), j(&format!("va_{name}")));
        assert_eq!(u(row, 200), j("roof"));
        assert_eq!(&row[208..224], &[0; 16]);
    }
    assert_eq!(doc.model("donor").unwrap().1, donor);
    Ok(())
}

#[test]
#[ignore = "requires WORKSHOP_REFERENCE_DIR"]
fn convertible_registration_keeps_stock_cars_unchanged() -> Result<()> {
    let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
    let mut doc = Doc::stock(fs::read(vi.join(MASTER))?)?;
    let banshee = doc.model("banshee").unwrap().1.to_vec();
    let hardtop = doc.model("carbonizzare").unwrap().1.to_vec();
    doc.insert("banshee", "roof_fixture", false)?;
    doc.set_car_flags("roof_fixture", true)?;
    doc.set_convertible("roof_fixture", "va_roof_fixture")?;
    doc.insert("carbonizzare", "second_fixture", false)?;
    doc.set_convertible("second_fixture", "va_second_fixture")?;
    doc.flush();
    let result = Doc::new(doc.data, 68, 0)?;
    let row = result.model("roof_fixture").unwrap().1;
    assert_eq!(u(row, 196), j("va_roof_fixture"));
    assert_eq!(u(row, 200), j("roof"));
    assert_eq!(&row[208..224], &[0; 16]);
    assert_eq!(row[539] & 4, 0);
    let second = result.model("second_fixture").unwrap().1;
    assert_eq!(u(second, 196), j("va_second_fixture"));
    assert_eq!(u(second, 200), j("roof"));
    assert_eq!(&second[208..224], &[0; 16]);
    assert_eq!(result.model("banshee").unwrap().1, banshee);
    assert_eq!(result.model("carbonizzare").unwrap().1, hardtop);
    Ok(())
}

#[test]
#[ignore = "requires WORKSHOP_REFERENCE_DIR"]
fn car_flags_clear_interior_extras_and_respect_the_source_roof() -> Result<()> {
    let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
    let mut doc = Doc::stock(fs::read(vi.join(MASTER))?)?;
    let donor = doc.model("banshee").unwrap().1.to_vec();
    assert_ne!(u(&donor, 536) & 0x0400_0000, 0);
    assert_ne!(donor[543] & 0x10, 0);
    let mut fixtures = Vec::new();
    for (name, fixed) in [("open_fixture", false), ("closed_fixture", true)] {
        doc.insert("banshee", name, false)?;
        let mut expected = doc.model(name).unwrap().1.to_vec();
        expected[543] &= !0x10;
        if fixed {
            expected[539] &= !4;
        }
        doc.set_car_flags(name, fixed)?;
        fixtures.push((name, expected));
    }
    doc.flush();
    let result = Doc::new(doc.data, 68, 0)?;
    assert_eq!(result.model("banshee").unwrap().1, donor);
    for (name, expected) in fixtures {
        assert_eq!(result.model(name).unwrap().1, expected, "{name}");
    }
    Ok(())
}
