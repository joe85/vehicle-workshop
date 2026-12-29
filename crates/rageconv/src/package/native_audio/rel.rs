//! Append private audio objects to hash-verified 1.0.2.1 REL images.
//! Never parse an arbitrary DLC REL with these fixed layouts.
use super::*;
use std::io::{Read, Seek, SeekFrom};
pub(super) const CONFIG: &str = "audioconfig.dat26.rel";
pub(super) const GAME: &str = "game_common.dat581.rel";
pub(super) const SOUNDS: &str = "sounds_common.dat166.rel";

fn stock(path: &Path, offset: u64, packed: usize, len: usize, sha: &str) -> Result<Vec<u8>> {
    let mut file = fs::File::open(path)?;
    file.seek(SeekFrom::Start(8192 + offset))?;
    let mut buf = vec![0; packed];
    file.read_exact(&mut buf)?;
    let mut pos = 0;
    let mut data = Vec::with_capacity(len);
    while data.len() < len {
        let part = buf.get(pos..).ok_or("Short audio metadata")?;
        let mut decoder = flate2::bufread::ZlibDecoder::new(part);
        let start = data.len();
        let n = 65536.min(len - start);
        if decoder
            .by_ref()
            .take(n as u64 + 1)
            .read_to_end(&mut data)
            .is_ok_and(|read| read == n)
        {
            pos += (decoder.total_in() as usize).next_multiple_of(16);
        } else {
            data.truncate(start);
            data.extend_from_slice(part.get(..n).ok_or("Missing audio page")?);
            pos += n;
        }
    }
    if digest(&data) != sha {
        return Err("Unsupported stock audio archive".into());
    }
    Ok(data)
}

// An index points into the payload relative to file offset 8. Reference
// locations, on the other hand, are absolute. Keep original objects in place.
struct Rel {
    body: Vec<u8>,
    names: Vec<u8>,
    index: HashMap<u32, usize>,
    wide: Vec<(u64, usize)>,
    fixups: [Vec<u32>; 3],
    refs: Vec<u64>,
    pointers: Vec<u32>,
}
impl Rel {
    fn new(b: Vec<u8>) -> Self {
        let stop = u(&b, 4) as usize + 8;
        let mut at = stop;
        for _ in 0..2 {
            at += 4 + u(&b, at) as usize;
        }
        let names = b[stop..at].to_vec();
        let mut take = |stride: usize| {
            let i = at + 4;
            at = i + u(&b, at) as usize * stride;
            b[i..at].chunks_exact(stride)
        };
        let index = take(8).map(|r| (u(r, 0), u(r, 4) as usize + 8)).collect();
        let wide = if u(&b, 0) == 581 {
            take(12).map(|r| (q(r, 0), u(r, 8) as usize + 8)).collect()
        } else {
            vec![]
        };
        let fixups = std::array::from_fn(|_| take(4).map(|r| u(r, 0)).collect());
        let refs = take(8).map(|r| q(r, 0)).collect();
        let pointers = take(4).map(|r| u(r, 0)).collect();
        let mut body = b;
        body.truncate(stop);
        Self {
            body,
            names,
            index,
            wide,
            fixups,
            refs,
            pointers,
        }
    }
    fn at(&self, id: u32) -> Result<usize> {
        self.index
            .get(&id)
            .copied()
            .ok_or_else(|| format!("Unknown audio object {id:08x}").into())
    }
    fn link(&self, at: usize) -> Result<u32> {
        Ok(*self
            .refs
            .get(u(&self.body, at) as usize)
            .ok_or("Unresolved audio link")? as u32)
    }
    fn append(
        &mut self,
        id: &str,
        old: usize,
        len: usize,
        links: &HashMap<u32, u32>,
    ) -> Result<usize> {
        let new = self.body.len();
        if self.index.insert(j(id), new).is_some() {
            return Err("Audio ID collision".into());
        }
        if !self.wide.is_empty() {
            self.wide.push((h(id), new));
        }
        self.body.extend_from_within(old..old + len);
        for set in &mut self.fixups {
            copy_positions(set, old, len, new);
        }
        for offset in copy_positions(&mut self.pointers, old, len, new) {
            let i = u(&self.body, offset) as usize;
            if let Some(&value) = self.refs.get(i) {
                if let Some(&target) = links.get(&(value as u32)) {
                    put(&mut self.body, offset, self.refs.len() as u32);
                    self.refs.push((value & 0xffffffff00000000) | target as u64);
                }
            }
        }
        Ok(new)
    }
    fn table(&mut self, key: u32, wide: bool, extra: &[(u64, usize)]) -> Result<()> {
        let start = self.at(key)?;
        // The index points at the sentinel, eight bytes into the lookup.
        // Without the leading (0, 1) pair the last two words of the preceding
        // object (e.g. 0.4f, 0.4f on an engine) become lookup metadata.
        if start < 8 || q(&self.body, start - 8) != 1u64 << 32 || u(&self.body, start) != 0x7fffffff
        {
            return Err("Unexpected vehicle audio lookup header".into());
        }
        let width = if wide { 12 } else { 8 };
        let n = u(&self.body, start + 4) as usize;
        let mut entries: Vec<_> = self.body[start + 8..start + 8 + n * width]
            .chunks_exact(width)
            .map(|r| {
                (
                    if wide { q(r, 0) } else { u(r, 0) as u64 },
                    u(r, width - 4) as usize + 8,
                )
            })
            .collect();
        entries.extend_from_slice(extra);
        entries.sort_unstable();
        if entries.windows(2).any(|x| x[0].0 == x[1].0) {
            return Err("Duplicate typed audio key".into());
        }
        self.body.extend_from_within(start - 8..start + 4);
        self.repoint(start, self.body.len() - 4);
        self.body.extend((entries.len() as u32).to_le_bytes());
        for (k, addr) in entries {
            self.body.extend_from_slice(&k.to_le_bytes()[..width - 4]);
            self.body.extend(((addr - 8) as u32).to_le_bytes());
        }
        Ok(())
    }
    fn repoint(&mut self, old: usize, new: usize) {
        for addr in self.index.values_mut() {
            if *addr == old {
                *addr = new
            }
        }
        for (_, addr) in &mut self.wide {
            if *addr == old {
                *addr = new
            }
        }
    }
    fn finish(mut self) -> Vec<u8> {
        let len = self.body.len() - 8;
        let b = &mut self.body;
        put(b, 4, len as u32);
        b.extend(self.names);
        let mut rows: Vec<_> = self.index.into_iter().collect();
        rows.sort_unstable_by_key(|&(key, _)| (key as u8, key));
        b.extend((rows.len() as u32).to_le_bytes());
        for (key, addr) in rows {
            b.extend(key.to_le_bytes());
            b.extend(((addr - 8) as u32).to_le_bytes());
        }
        if !self.wide.is_empty() {
            self.wide.sort_unstable_by_key(|&(key, _)| (key as u8, key));
            b.extend((self.wide.len() as u32).to_le_bytes());
            for (key, addr) in self.wide {
                b.extend(key.to_le_bytes());
                b.extend(((addr - 8) as u32).to_le_bytes());
            }
        }
        for offsets in self.fixups {
            b.extend((offsets.len() as u32).to_le_bytes());
            b.extend(pack(offsets));
        }
        b.extend((self.refs.len() as u32).to_le_bytes());
        for r in self.refs {
            b.extend(r.to_le_bytes());
        }
        b.extend((self.pointers.len() as u32).to_le_bytes());
        b.extend(pack(self.pointers));
        self.body
    }
}
fn copy_positions(v: &mut Vec<u32>, old: usize, len: usize, new: usize) -> Vec<usize> {
    let lo = v.partition_point(|&x| (x as usize) < old);
    let hi = v.partition_point(|&x| (x as usize) < old + len);
    let result: Vec<_> = v[lo..hi]
        .iter()
        .map(|&x| new + (x as usize - old))
        .collect();
    v.extend(result.iter().map(|&x| x as u32));
    result
}

// Only the paths from the six-channel engine controller to the granular
// sources. Auxiliary sounds (gearbox, doors etc.) retain their stock links.
const ROUTE: [(u32, usize); 26] = [
    (0x7c50c148, 43),
    (0x91794d0d, 43),
    (0xd39235cf, 27),
    (0x38b320d6, 27),
    (0xd179af45, 27),
    (0xe8cd8ffb, 27),
    (0x85cddbd6, 27),
    (0x2c6688e4, 27),
    (0x58d0de73, 14),
    (0x6b430d2f, 16),
    (0x62d3d602, 218),
    (0x4584d0a9, 143),
    (0x9004f2a3, 43),
    (0x3f20dd34, 43),
    (0xa45dce5a, 43),
    (0xc3beba59, 43),
    (0xf62db9ec, 136),
    (0x2d698e82, 11),
    (0xeb49baab, 417),
    (0x7bcaf54a, 334),
    (0xed64d06e, 95),
    (0x9d1ef5f3, 20),
    (0xf0858951, 132),
    (0x8cdae03f, 147),
    (0x3de8d2e0, 147),
    (0xe90d863b, 147),
];
pub(super) struct Tables {
    config: Rel,
    game: Rel,
    sounds: Rel,
    banks: Vec<(u32, u32)>,
    extra: [Vec<(u64, usize)>; 4],
}
impl Tables {
    pub fn load(path: &Path) -> Result<Self> {
        let config = Rel::new(stock(
            path,
            12288,
            4896,
            17964,
            "725398e5f5267e1da78a82b8582a68950d72c3dc8adb0d97b54eda40274c19f2",
        )?);
        let game = Rel::new(stock(
            path,
            614400,
            7032960,
            19947076,
            "4be33648f35b01a16078319e5d39a129c1c868fe2d95bed22282d814a250b143",
        )?);
        let sounds = Rel::new(stock(
            path,
            11534336,
            5792128,
            15574463,
            "6ee6638ac7f5b1ad308a6f6971500434b1f03272a02cf14daa3efe2ebd236a7d",
        )?);
        Ok(Self {
            config,
            game,
            sounds,
            banks: vec![],
            extra: Default::default(),
        })
    }
    // Motor events use the spawn model lookup in both widths. Keep the
    // donor's sound group intact, including its engine and window motor.
    pub fn inherit(&mut self, model: &str, donor: &str) -> Result<bool> {
        let g = &mut self.game;
        let Ok(car) = g.at(j(donor)) else {
            return Ok(false);
        };
        if u(&g.body, car) != 9 {
            return Ok(false);
        }
        let target = g.append(model, car, 108, &HashMap::new())?;
        put(&mut g.body, target + 8, j(model));
        self.extra[0].push((j(model) as u64, target));
        self.extra[1].push((h(model), target));
        Ok(true)
    }
    fn update_lookups(&mut self) -> Result<()> {
        for (i, table) in [0xfe43d92c, 0xd854b167, 0x68673ed7, 0xe5999c86]
            .into_iter()
            .enumerate()
        {
            if !self.extra[i].is_empty() {
                self.game.table(table, i == 1, &self.extra[i])?;
            }
        }
        Ok(())
    }
    pub fn finish_vehicles(mut self) -> Result<Vec<u8>> {
        self.update_lookups()?;
        Ok(self.game.finish())
    }
    pub fn register(&mut self, pack: &str, names: Vec<u8>, size: u32) -> Result<()> {
        // 1.0.2.1 has 19 pairs of engine streaming buffers. Match the
        // registered physical slot, rounded up to a packet boundary.
        let aligned = wavepack::CAPACITY.next_multiple_of(2048) as u32;
        for i in 0..19 {
            for off in [6936 + 44 * i, 6948 + 44 * i] {
                if u(&self.config.body, off) != 1_196_032 {
                    return Err("Unexpected stock engine buffer size".into());
                }
                put(&mut self.config.body, off, aligned);
            }
        }
        self.sounds.names = names;
        self.banks.push((bank_id(pack), size));
        Ok(())
    }
    pub fn add(&mut self, model: &str, key: &str, template: &str, prefix: &str) -> Result<()> {
        let &(bank, _) = self
            .banks
            .first()
            .ok_or("Missing engine bank registration")?;
        let g = &mut self.game;
        let car = g.at(j(template))?;
        if u(&g.body, car) != 9 {
            return Err("Unsupported vehicle audio class".into());
        }
        let group_id = g.link(car + 12)?;
        let group = g.at(group_id)?;
        if u(&g.body, group) != 168 {
            return Err("Unsupported vehicle audio group".into());
        }
        let member = (0..u(&g.body, group + 4) as usize)
            .map(|i| group + 8 + i * 8)
            .find(|&i| u(&g.body, i) == j("engine"))
            .ok_or("Missing native engine slot")?;
        let eng_id = g.link(member + 4)?;
        let eng = g.at(eng_id)?;
        if u(&g.body, eng) != 139 {
            return Err("Unsupported engine audio class".into());
        }
        let old_root = g.link(eng + 388)?;
        let names: HashMap<_, _> = ROUTE
            .iter()
            .map(|&(k, _)| (k, format!("{key}_{k:08x}")))
            .collect();
        let map = names
            .iter()
            .map(|(&k, s)| (k, j(s)))
            .collect::<HashMap<_, _>>();
        let mut channels = 0;
        for (k, len) in ROUTE {
            let s = &mut self.sounds;
            let loc = s.append(&names[&k], s.at(k)?, len, &map)?;
            if s.body[loc] == 69 {
                let original = u(&s.body, loc + 9);
                let track = pcm::TRACKS
                    .iter()
                    .find(|t| j(t) == original)
                    .ok_or("Unexpected engine channel")?;
                put(&mut s.body, loc + 5, bank);
                put(&mut s.body, loc + 9, j(&format!("{prefix}{track}")));
                channels += 1;
            }
        }
        if channels != 6 {
            return Err("Bad native channel count".into());
        }
        let group_name = format!("{key}_group");
        let eng_name = format!("{key}_engine");
        // The car itself is keyed by its spawn model in both lookup widths.
        // Keep the model-specific stem for private subobjects.
        let target = g.append(
            model,
            car,
            108,
            &HashMap::from([(group_id, j(&group_name))]),
        )?;
        put(&mut g.body, target + 8, j(model));
        let new_group = g.append(
            &group_name,
            group,
            8 + u(&g.body, group + 4) as usize * 8,
            &HashMap::from([(eng_id, j(&eng_name))]),
        )?;
        let new_eng = g.append(
            &eng_name,
            eng,
            540,
            &HashMap::from([(old_root, map[&0x58d0de73])]),
        )?;
        if g.link(target + 12)? != j(&group_name)
            || g.link(new_group + member - group + 4)? != j(&eng_name)
            || g.link(new_eng + 388)? != map[&0x58d0de73]
        {
            return Err("Broken private engine references".into());
        }
        self.extra[0].push((j(model) as u64, target));
        self.extra[1].push((h(model), target));
        self.extra[2].push((j(&eng_name) as u64, new_eng));
        self.extra[3].push((j(&group_name) as u64, new_group));
        Ok(())
    }
    pub fn finish(mut self) -> Result<[(&'static str, Vec<u8>); 3]> {
        self.update_lookups()?;
        let cfg = &mut self.config;
        let base = cfg.at(j("BankSizes"))?;
        let size = u(&cfg.body, base + 8) as usize;
        let new = cfg.body.len();
        cfg.repoint(base, new);
        cfg.body.extend_from_within(base..base + 12 + size * 24);
        put(&mut cfg.body, new + 8, (size + self.banks.len()) as u32);
        for (hash, len) in self.banks {
            if cfg.body[base + 12..base + 12 + 24 * size]
                .chunks_exact(24)
                .any(|r| u(r, 0) == hash)
            {
                return Err("Engine bank name collision".into());
            }
            cfg.body.extend(pack([hash, len, len, 2048, 0x4043a576, 1]));
        }
        Ok([
            (CONFIG, self.config.finish()),
            (GAME, self.game.finish()),
            (SOUNDS, self.sounds.finish()),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relocated_lookup_keeps_the_prefix_and_both_indices() -> Result<()> {
        // One narrow entry, followed by the end of an engine record.
        let mut rel = Rel {
            body: pack([
                581,
                0,
                0,
                1,
                0x7fffffff,
                1,
                10,
                4,
                0.4f32.to_bits(),
                0.4f32.to_bits(),
            ]),
            names: vec![],
            index: HashMap::from([(1, 16)]),
            wide: vec![(2, 16)],
            fixups: Default::default(),
            refs: vec![],
            pointers: vec![],
        };
        rel.table(1, false, &[(5, 8)])?;
        let pos = rel.at(1)?;
        assert_eq!(rel.wide, vec![(2, pos)]);
        assert_eq!(
            &rel.body[pos - 8..],
            pack([0, 1, 0x7fffffff, 2, 5, 0, 10, 4])
        );
        put(&mut rel.body, pos - 4, 0.4f32.to_bits());
        assert!(rel.table(1, false, &[]).is_err());
        Ok(())
    }

    fn lookup(g: &Rel, model: &str) -> Result<usize> {
        let mut car = None;
        for (table, width, hash) in [(0xfe43d92c, 8, j(model) as u64), (0xd854b167, 12, h(model))] {
            let p = g.at(table)?;
            let n = u(&g.body, p + 4) as usize;
            let row = g.body[p + 8..p + 8 + n * width]
                .chunks_exact(width)
                .find(|r| (if width == 8 { u(r, 0) as u64 } else { q(r, 0) }) == hash)
                .ok_or_else(|| format!("Missing {width}-byte lookup for {model}"))?;
            let at = 8 + u(row, width - 4) as usize;
            if let Some(old) = car {
                assert_eq!(old, at, "{model}");
            }
            car = Some(at);
        }
        Ok(car.unwrap())
    }

    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR and RAGECONV_AUDIO_ARCHIVE"]
    fn stock_audio_uses_model_keys() -> Result<()> {
        let vi = PathBuf::from(std::env::var("WORKSHOP_REFERENCE_DIR")?);
        let doc = Doc::stock(fs::read(vi.join(MASTER))?)?;
        let g = Tables::load(Path::new(&std::env::var("RAGECONV_AUDIO_ARCHIVE")?))?.game;
        let mut matched = 0;
        for (_, row) in doc.rows(0xe59aa857, 1152) {
            let (block, off) = loc(q(row, 8));
            let raw = doc.blocks[block].1[off..]
                .split(|&c| c == 0)
                .next()
                .unwrap();
            let name = std::str::from_utf8(raw)?.to_ascii_lowercase();
            if let Ok(at) = g.at(j(&name)) {
                if u(&g.body, at) != 9 {
                    continue;
                }
                assert_eq!(lookup(&g, &name)?, at);
                assert_eq!(u(row, 252), 0, "{name}");
                matched += 1;
            }
        }
        println!("Verified {matched} model audio lookups in both tables");
        assert_eq!(matched, 255);
        Ok(())
    }

    #[test]
    #[ignore = "requires RAGECONV_AUDIO_ARCHIVE pointing to a local 1.0.2.1 audio.rpf"]
    fn windows_keep_the_donor_group_in_both_indices() -> Result<()> {
        let mut tables = Tables::load(Path::new(&std::env::var("RAGECONV_AUDIO_ARCHIVE")?))?;
        let name = "workshop_window_test_gta5";
        assert!(tables.inherit(name, "jugular")?);
        let g = Rel::new(tables.finish_vehicles()?);
        let car = lookup(&g, name)?;
        let stock = lookup(&g, "jugular")?;
        assert_ne!(car, stock);
        assert_eq!(u(&g.body, car + 8), j(name));
        assert_eq!(g.link(car + 12)?, g.link(stock + 12)?);
        Ok(())
    }
    #[test]
    #[ignore = "requires a local audio archive"]
    fn two_independent_engines_keep_stock_payloads() -> Result<()> {
        let mut tables = Tables::load(Path::new(&std::env::var("RAGECONV_AUDIO_ARCHIVE")?))?;
        let pack_name = "vw_engine_0000000000000000";
        tables.register(pack_name, tables.sounds.names.clone(), 4096)?;
        let original = [&tables.config, &tables.game, &tables.sounds]
            .map(|table| (table.body.len(), digest(&table.body[8..])));
        let keys = ["vw_engine_0000000000000001", "vw_engine_0000000000000002"];
        let models = ["engine_test_a_gta5", "engine_test_b_gta5"];
        assert!(tables.inherit("other_car_gta5", "jugular")?);
        for (model, key) in models.into_iter().zip(keys) {
            tables.add(model, key, "dominator", key)?;
        }
        let files = tables.finish()?;
        for ((_, bytes), (end, hash)) in files.iter().zip(original) {
            assert_eq!(digest(&bytes[8..end]), hash);
        }
        let [(_, config), (_, game), (_, sounds)] = files;
        let cfg = Rel::new(config);
        let g = Rel::new(game);
        let s = Rel::new(sounds);
        for id in [0xfe43d92c, 0xd854b167, 0x68673ed7, 0xe5999c86] {
            let pos = g.at(id)?;
            assert_eq!(&g.body[pos - 8..pos + 4], pack([0, 1, 0x7fffffff]));
            assert!(g.wide.iter().any(|&(_, offset)| offset == pos));
        }
        let bank_sizes = cfg.at(j("BankSizes"))?;
        for (model, key) in models.into_iter().zip(keys) {
            let car = g.at(j(model))?;
            assert_eq!(u(&g.body, car + 8), j(model));
            assert!(g.wide.contains(&(h(model), car)));
            assert!(!g.index.contains_key(&j(key)));
            assert_eq!(lookup(&g, model)?, car);
            let group = g.at(g.link(car + 12)?)?;
            let slot = (0..u(&g.body, group + 4) as usize)
                .map(|i| group + 8 + 8 * i)
                .find(|&at| u(&g.body, at) == j("engine"))
                .unwrap();
            let engine = g.at(g.link(slot + 4)?)?;
            assert_eq!(g.link(engine + 388)?, j(&format!("{key}_58d0de73")));
            let mut count = 0;
            for (id, _) in ROUTE {
                let at = s.at(j(&format!("{key}_{id:08x}")))?;
                if s.body[at] == 69 {
                    count += 1;
                    assert_eq!(u(&s.body, at + 5), bank_id(pack_name));
                    assert!(pcm::TRACKS
                        .iter()
                        .any(|t| j(&format!("{key}{t}")) == u(&s.body, at + 9)));
                }
            }
            assert_eq!(count, 6);
            assert!(cfg.body[bank_sizes + 12..]
                .chunks_exact(24)
                .any(|row| u(row, 0) == bank_id(pack_name)));
        }
        Ok(())
    }
}
