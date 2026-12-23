//! Read loose assets and open GTA V RPF7 archives. No external unpacker.
use super::{err, safe, Result, LIMIT};
use flate2::read::DeflateDecoder;
use sevenz_rust2::{ArchiveReader, Password};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::Path,
};

const MAX_FILES: usize = 4096;
const MAX_NESTED_ENTRIES: usize = 65_536;

fn asset(name: &str) -> bool {
    [".yft", ".ytd", ".meta"].iter().any(|s| name.ends_with(s))
}

fn base(raw: &str) -> Result<String> {
    if raw.starts_with(['/', '\\'])
        || raw.contains(':')
        || raw.split(['/', '\\']).any(|s| s == "..")
    {
        return Err("Unsafe archive path.".into());
    }
    Ok(raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase())
}

fn read_exact_size(reader: &mut dyn Read, size: u64) -> Result<Vec<u8>> {
    if size == 0 || size > LIMIT {
        return Err("Empty or oversized asset.".into());
    }
    let mut data = Vec::new();
    reader.take(size + 1).read_to_end(&mut data).map_err(err)?;
    if data.len() as u64 != size {
        return Err("Unexpected archive entry length.".into());
    }
    Ok(data)
}

#[derive(Default)]
struct Assets {
    branch: Option<String>,
    files: BTreeMap<String, Vec<u8>>,
    attachments: BTreeMap<String, BTreeMap<String, Vec<u8>>>,
    size: u64,
}
impl Assets {
    fn add(&mut self, name: String, data: Vec<u8>) -> Result<()> {
        self.size += data.len() as u64;
        if self.size > LIMIT || self.files.len() >= MAX_FILES {
            return Err("Too many extracted assets.".into());
        }
        if !safe(&name) || self.files.contains_key(&name) {
            return Err(format!("Unsafe or duplicate asset name — {name}"));
        }
        self.files.insert(name, data);
        Ok(())
    }

    fn add_attachment(&mut self, base: &str, name: String, data: Vec<u8>) -> Result<()> {
        self.size += data.len() as u64;
        let count = self.files.len() + self.attachments.values().map(BTreeMap::len).sum::<usize>();
        if self.size > LIMIT || count >= MAX_FILES {
            return Err("Too many extracted assets.".into());
        }
        let parts = self.attachments.entry(base.to_owned()).or_default();
        if !safe(base)
            || !safe(&name)
            || self.files.contains_key(&name)
            || parts.contains_key(&name)
        {
            return Err(format!("Unsafe or duplicate asset name — {name}"));
        }
        parts.insert(name, data);
        Ok(())
    }
}

fn model(file: &str) -> Option<&str> {
    let stem = file.strip_suffix(".yft")?;
    Some(
        stem.strip_suffix("_hi")
            .or_else(|| stem.strip_suffix("_mid"))
            .unwrap_or(stem),
    )
}

// Inside a `<base>_mods.rpf` walk only that model's part YFTs belong to the vehicle.
fn part(name: &str, base: &str) -> bool {
    name.strip_suffix(".yft")
        .and_then(|stem| stem.strip_prefix(base))
        .is_some_and(|rest| rest.starts_with('_'))
}

// Scope identical metadata names to their source folder or top-level DLC.
// Archive paths are only keys here, never filesystem destinations.
#[derive(Default)]
pub(super) struct Catalog {
    groups: BTreeMap<String, Assets>,
    models: BTreeMap<String, String>,
}

impl Catalog {
    fn index(&mut self) -> Result<()> {
        for (scope, assets) in &self.groups {
            for name in assets.files.keys().filter_map(|f| model(f)) {
                if !safe(name) {
                    return Err("Invalid model name.".into());
                }
                if let Some(other) = self.models.insert(name.into(), scope.clone()) {
                    if other != *scope {
                        return Err(format!(
                            "Multiple versions of {name} found in different folders."
                        ));
                    }
                }
            }
        }
        // Associate data/ with its sibling stream/ using the nearest common
        // ancestor. A folder outside all vehicle branches is shared.
        let scopes: BTreeSet<_> = self.models.values().cloned().collect();
        let mut branches = BTreeSet::new();
        for scope in &scopes {
            branches.insert(scope.as_str());
            let mut parent = scope.as_str();
            while let Some((prefix, _)) = parent.rsplit_once('/') {
                if !branches.insert(prefix) {
                    break;
                }
                parent = prefix;
            }
        }
        for (folder, group) in &mut self.groups {
            if scopes.contains(folder) {
                continue;
            }
            let mut prefix = folder.as_str();
            while !prefix.is_empty() && !branches.contains(prefix) {
                prefix = prefix.rsplit_once('/').map_or("", |(dir, _)| dir);
            }
            if !prefix.is_empty() {
                group.branch = Some(prefix.to_owned());
            }
        }
        Ok(())
    }

    pub(super) fn names(&self) -> Vec<String> {
        self.models.keys().cloned().collect()
    }

    fn files(&self, name: &str) -> Result<BTreeMap<&str, &[u8]>> {
        let scope = self.models.get(name).ok_or("Unknown vehicle selection.")?;
        let mut files = BTreeMap::new();
        for (folder, group) in &self.groups {
            // Include shared data folders, but never take a sibling vehicle's metadata.
            if folder != scope && group.files.keys().any(|f| model(f).is_some()) {
                continue;
            }
            if let Some(branch) = &group.branch {
                if scope != branch
                    && !scope
                        .strip_prefix(branch)
                        .is_some_and(|s| s.starts_with('/'))
                {
                    continue;
                }
            }
            for (file, bytes) in &group.files {
                if model(file).is_some_and(|owner| owner != name) {
                    continue;
                }
                if let Some(stem) = file.strip_suffix(".ytd") {
                    let owner = stem.strip_suffix("+hi").unwrap_or(stem);
                    if owner != name && self.models.contains_key(owner) {
                        continue;
                    }
                }
                if folder != scope && self.groups[scope].files.contains_key(file) {
                    continue;
                }
                if files.insert(file.as_str(), bytes.as_slice()).is_some() {
                    return Err(format!("Ambiguous shared asset: {file}"));
                }
            }
        }
        for (file, bytes) in self
            .groups
            .values()
            .filter_map(|group| group.attachments.get(name))
            .flatten()
        {
            if files.insert(file.as_str(), bytes.as_slice()).is_some() {
                return Err(format!("Ambiguous shared asset: {file}"));
            }
        }
        Ok(files)
    }

    pub(super) fn publish(self, library: &Path, selected: Vec<String>) -> Result<Vec<String>> {
        let mut unique = BTreeSet::new();
        let mut remaining = LIMIT;
        let mut plans = Vec::new();
        let mut remaining_files = MAX_FILES;
        for name in &selected {
            if !self.models.contains_key(name) || !unique.insert(name) {
                return Err("Invalid vehicle selection.".into());
            }
            if library.join(name).exists() {
                return Err(format!("{name} is already in Imports."));
            }
            let files = self.files(name)?;
            remaining_files = remaining_files
                .checked_sub(files.len())
                .ok_or("Too many output files. Import fewer vehicles at a time.")?;
            for bytes in files.values() {
                remaining = remaining
                    .checked_sub(bytes.len() as u64)
                    .ok_or("Selected vehicles exceed 1 GiB. Import fewer at a time.")?;
            }
            plans.push(files);
        }
        if selected.is_empty() {
            return Ok(selected);
        }
        fs::create_dir_all(library).map_err(err)?;
        let stage = tempfile::tempdir_in(library).map_err(err)?;
        for (name, files) in selected.iter().zip(plans) {
            let dir = stage.path().join(name);
            fs::create_dir(&dir).map_err(err)?;
            for (file, bytes) in files {
                fs::File::create_new(dir.join(file))
                    .map_err(err)?
                    .write_all(bytes)
                    .map_err(err)?;
            }
        }
        for (i, name) in selected.iter().enumerate() {
            if let Err(e) = fs::rename(stage.path().join(name), library.join(name)) {
                for previous in &selected[..i] {
                    fs::rename(library.join(previous), stage.path().join(previous)).map_err(err)?;
                }
                return Err(err(e));
            }
        }
        Ok(selected)
    }
}

#[derive(Default)]
struct Import {
    loose: Catalog,
    addons: Catalog,
    packed: Assets,
    packed_bytes: u64,
    outer_bytes: u64,
    expanded: u64,
    records: usize,
    has_map: bool,
}
impl Import {
    fn entry(&mut self, raw: &str, size: u64, reader: &mut dyn Read) -> Result<()> {
        let name = base(raw)?;
        self.has_map |= name.ends_with(".ymap");
        if !asset(&name) && !name.ends_with(".rpf") {
            return Ok(());
        }
        if size > LIMIT - self.outer_bytes {
            return Err("Selected archive files exceed 1 GiB.".into());
        }
        self.outer_bytes += size;
        let data = read_exact_size(reader, size)?;
        self.ingest(raw, name, data)
    }

    fn ingest(&mut self, raw: &str, name: String, data: Vec<u8>) -> Result<()> {
        if name.ends_with(".rpf") {
            self.rpf_into(&data, 0, name.strip_suffix("_mods.rpf"))
                .map_err(|e| format!("{name} — {e}"))?;
            if self
                .addons
                .groups
                .insert(
                    raw.replace('\\', "/").to_ascii_lowercase(),
                    std::mem::take(&mut self.packed),
                )
                .is_some()
            {
                return Err("Duplicate RPF path.".into());
            }
            Ok(())
        } else {
            let folder = raw.rsplit_once(['/', '\\']).map_or("", |(dir, _)| dir);
            self.loose
                .groups
                .entry(folder.replace('\\', "/").to_ascii_lowercase())
                .or_default()
                .add(name, data)
        }
    }

    #[cfg(test)]
    fn rpf(&mut self, data: &[u8], depth: usize) -> Result<()> {
        self.rpf_into(data, depth, None)
    }

    fn rpf_into(&mut self, data: &[u8], depth: usize, attach_to: Option<&str>) -> Result<()> {
        if depth > 6 {
            return Err("Too many nested RPF archives.".into());
        }
        if data.len() < 16 || &data[..4] != b"7FPR" {
            return Err("Expected a GTA V RPF7 archive.".into());
        }
        if !matches!(word(data, 12), 0 | 0x4e45504f) {
            return Err("Only unencrypted RPF7 add-ons are supported.".into());
        }
        let count = word(data, 4) as usize;
        if count > MAX_NESTED_ENTRIES - self.records {
            return Err("RPF entry limit exceeded.".into());
        }
        self.records += count;
        let end = 16 + 16 * count;
        let names_end = end + word(data, 8) as usize;
        let names = data.get(end..names_end).ok_or("Truncated RPF directory.")?;
        for row in data[16..end].chunks_exact(16) {
            let flags = word(row, 4);
            if flags == 0x7fffff00 {
                continue;
            }
            let at = (word(row, 0) & 0xffff) as usize;
            let tail = names.get(at..).ok_or("Invalid RPF name offset.")?;
            let len = tail
                .iter()
                .take(1024)
                .position(|&b| b == 0)
                .ok_or("Invalid RPF name.")?;
            let name = base(&String::from_utf8_lossy(&tail[..len]))?;
            if attach_to.is_some_and(|base| !part(&name, base)) {
                continue;
            }
            self.has_map |= name.ends_with(".ymap");
            if !asset(&name) && !name.ends_with(".rpf") {
                continue;
            }
            let resource = flags & 0x80000000 != 0;
            let offset = ((flags >> 8) & 0x7fffff) as usize * 512;
            if offset < names_end {
                return Err("RPF entry overlaps its directory.".into());
            }
            let stored = (word(row, 0) >> 16 | (flags & 255) << 16) as usize;
            let mut size = stored;
            let sys = word(row, 8);
            let gfx = word(row, 12);
            if !resource {
                if gfx != 0 {
                    return Err(format!("Encrypted RPF entry {name} is unsupported."));
                }
                if stored == 0 {
                    size = sys as usize
                }
            } else if stored == 0xffffff {
                // Large resources repurpose four RSC7 header bytes for the true length.
                let h = data
                    .get(offset..offset + 16)
                    .ok_or("Missing large resource header.")?;
                size = u32::from_le_bytes([h[7], h[14], h[5], h[2]]) as usize;
            }
            let raw = data
                .get(offset..offset + size)
                .ok_or_else(|| format!("Truncated RPF entry {name}"))?;
            if raw.is_empty() {
                return Err(format!("Empty RPF entry {name}"));
            }
            let decoded;
            let bytes = if !resource && stored != 0 {
                if u64::from(sys) > LIMIT - self.expanded {
                    return Err("RPF expansion exceeds 1 GiB.".into());
                }
                self.expanded += u64::from(sys);
                decoded = read_exact_size(&mut DeflateDecoder::new(raw), sys.into())?;
                &decoded[..]
            } else {
                raw
            };
            if name.ends_with(".rpf") {
                let (inner, attach) = match name.strip_suffix("_mods.rpf") {
                    Some(base) => (bytes, Some(base)),
                    None => (bytes, None),
                };
                self.rpf_into(inner, depth + 1, attach)
                    .map_err(|e| format!("{name} — {e}"))?;
            } else {
                if bytes.len() as u64 > LIMIT - self.packed_bytes {
                    return Err("RPF output exceeds 1 GiB.".into());
                }
                self.packed_bytes += bytes.len() as u64;
                let mut payload = bytes.to_vec();
                if resource {
                    if size < 16 {
                        return Err(format!("Truncated resource {name}"));
                    }
                    let version = ((sys >> 28) << 4) | (gfx >> 28);
                    payload[..4].copy_from_slice(b"RSC7");
                    payload[4..8].copy_from_slice(&version.to_le_bytes());
                    payload[8..12].copy_from_slice(&sys.to_le_bytes());
                    payload[12..16].copy_from_slice(&gfx.to_le_bytes());
                }
                match attach_to {
                    Some(base) => self.packed.add_attachment(base, name, payload)?,
                    None => self.packed.add(name, payload)?,
                }
            }
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Catalog> {
        self.addons.index()?;
        if !self.addons.models.is_empty() {
            return Ok(self.addons);
        }
        // A loose base still owns the shell kept in a top-level `<base>_mods.rpf`.
        for (folder, assets) in std::mem::take(&mut self.addons.groups) {
            let group = self.loose.groups.entry(folder).or_default();
            for (base, parts) in assets.attachments {
                for (name, data) in parts {
                    group.add_attachment(&base, name, data)?;
                }
            }
        }
        self.loose.index()?;
        if self.loose.models.is_empty() {
            if self.has_map {
                return Err("This archive contains map placements (.ymap) but no vehicle model (.yft). Workshop can only import drivable vehicles.".into());
            }
            return Err("No GTA V vehicle YFT was found in this archive.".into());
        }
        Ok(self.loose)
    }
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

pub(super) fn inspect(path: &Path) -> Result<Catalog> {
    let file = fs::File::open(path).map_err(err)?;
    if file.metadata().map_err(err)?.len() > LIMIT {
        return Err("Archive exceeds 1 GiB.".into());
    }
    let mut job = Import::default();
    match path
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "zip" => {
            let mut zip = zip::ZipArchive::new(file).map_err(err)?;
            if zip.len() > MAX_FILES {
                return Err("Too many ZIP entries.".into());
            }
            for i in 0..zip.len() {
                let mut entry = zip.by_index(i).map_err(err)?;
                if entry.is_symlink() {
                    return Err("Archive links are unsupported.".into());
                }
                if entry.is_dir() {
                    continue;
                }
                job.entry(&entry.name().to_owned(), entry.size(), &mut entry)?;
            }
        }
        "7z" => {
            let mut reader =
                ArchiveReader::new_with_memory_limit(file, Password::empty(), 256 * 1024)
                    .map_err(err)?;
            let entries = &reader.archive().files;
            if entries.len() > MAX_FILES
                || entries
                    .iter()
                    .try_fold(0u64, |n, e| n.checked_add(e.size()))
                    .is_none_or(|n| n > LIMIT)
            {
                return Err("7z exceeds 4096 entries or 1 GiB unpacked.".into());
            }
            reader
                .for_each_entries(|e, input| {
                    if !e.is_directory() {
                        job.entry(e.name(), e.size(), input)
                            .map_err(|s| sevenz_rust2::Error::Other(s.into()))?;
                    }
                    Ok(true)
                })
                .map_err(err)?;
        }
        "rar" => {
            // Read selected entries in memory. Never let UnRAR write archive paths.
            let mut reader = unrar::Archive::new(path)
                .open_for_processing()
                .map_err(err)?;
            if !matches!(reader.volume_info(), unrar::VolumeInfo::None) {
                return Err("Multi-part RAR archives are unsupported.".into());
            }
            if reader.has_encrypted_headers() {
                return Err("Password-protected RAR archives are unsupported.".into());
            }
            let mut count = 0;
            let mut total = 0;
            while let Some(file) = reader.read_header().map_err(err)? {
                let header = file.entry();
                count += 1;
                let size = header.unpacked_size;
                if count > MAX_FILES || size > LIMIT - total {
                    return Err("RAR exceeds 4096 entries or 1 GiB unpacked.".into());
                }
                total += size;
                if header.is_encrypted() || header.is_split() {
                    return Err("Password-protected or split RAR entries are unsupported.".into());
                }
                let raw = header.filename.to_string_lossy().into_owned();
                let name = base(&raw)?;
                job.has_map |= !header.is_directory() && name.ends_with(".ymap");
                if header.is_directory() || !(asset(&name) || name.ends_with(".rpf")) {
                    reader = file.skip().map_err(err)?;
                    continue;
                }
                let (data, next) = file.read().map_err(err)?;
                if data.is_empty() || data.len() as u64 != size {
                    return Err(format!("Empty or truncated RAR entry — {name}"));
                }
                job.ingest(&raw, name, data)?;
                reader = next;
            }
        }
        _ => return Err("Choose a ZIP, 7z or RAR vehicle archive.".into()),
    }
    job.finish()
}

#[cfg(test)]
pub(super) fn extract(path: &Path, library: &Path) -> Result<String> {
    let catalog = inspect(path)?;
    let names = catalog.names();
    if names.len() != 1 {
        return Err("Selection needed".into());
    }
    Ok(catalog.publish(library, names)?.remove(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(entries: &[(&str, &[u8])]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vehicles.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
        for &(file, bytes) in entries {
            zip.start_file(file, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        dir
    }

    #[test]
    fn selection_is_deferred_and_keeps_lods_and_shared_assets() {
        let dir = pack(&[
            ("A.yft", b"a"),
            ("A_hi.yft", b"hi"),
            ("a_mid.yft", b"mid"),
            ("a.ytd", b"tex"),
            ("b.yft", b"b"),
            ("b.ytd", b"other"),
            ("shared.ytd", b"s"),
            ("vehicles.meta", b"both"),
        ]);
        let library = dir.path().join("imports");
        let scan = || inspect(&dir.path().join("vehicles.zip")).unwrap();
        assert_eq!(scan().names(), ["a", "b"]);
        scan().publish(&library, vec![]).unwrap();
        assert!(scan().publish(&library, vec!["../x".into()]).is_err());
        assert!(!library.exists());
        scan().publish(&library, vec!["a".into()]).unwrap();
        assert!(!library.join("b").exists());
        assert_eq!(fs::read_dir(library.join("a")).unwrap().count(), 6);
        assert!(library.join("a/a_mid.yft").exists());
        assert!(!library.join("a/b.ytd").exists());
        assert!(scan()
            .publish(&library, vec!["b".into(), "a".into()])
            .is_err());
        assert!(!library.join("b").exists());
    }

    #[test]
    fn separate_addons_can_share_filenames() {
        let a = container("a.yft", [0, 256, 1, 0], b"a");
        let b = container("b.yft", [0, 256, 1, 0], b"b");
        for dir in [
            pack(&[("one/dlc.rpf", &a), ("two/dlc.rpf", &b)]),
            pack(&[
                ("one/stream/a.yft", b"a"),
                ("one/data/vehicles.meta", b"a"),
                ("two/stream/b.yft", b"b"),
                ("two/data/vehicles.meta", b"b"),
            ]),
        ] {
            let catalog = inspect(&dir.path().join("vehicles.zip")).unwrap();
            let names = catalog.names();
            assert_eq!(names, ["a", "b"]);
            catalog.publish(dir.path(), names).unwrap();
            for n in ["a", "b"] {
                let folder = dir.path().join(n);
                assert_eq!(
                    fs::read(folder.join(format!("{n}.yft"))).unwrap(),
                    n.as_bytes()
                );
                if folder.join("vehicles.meta").exists() {
                    assert_eq!(
                        fs::read(folder.join("vehicles.meta")).unwrap(),
                        n.as_bytes()
                    );
                }
            }
        }
    }

    #[test]
    fn invalid_rar_does_not_publish() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken.RAR");
        fs::write(&path, b"Rar!\x1a\x07\x01\x00").unwrap();
        let library = dir.path().join("imports");
        let error = extract(&path, &library).unwrap_err();
        assert!(!error.starts_with("Choose a ZIP"));
        assert!(!library.exists());
    }

    #[test]
    #[ignore = "requires a local single-vehicle RAR in WORKSHOP_TEST_RAR"]
    fn import_vehicle_rar() {
        let path = std::env::var_os("WORKSHOP_TEST_RAR").unwrap();
        let library = tempfile::tempdir().unwrap();
        let name = extract(Path::new(&path), library.path()).unwrap();
        let folder = library.path().join(&name);
        println!("{name}: {} files", fs::read_dir(&folder).unwrap().count());
        assert!(folder.join("voyage_roof.yft").is_file());
        for ext in ["yft", "ytd"] {
            let data = fs::read(folder.join(format!("{name}.{ext}"))).unwrap();
            assert!(data.starts_with(b"RSC7"));
        }
    }

    // One entry in sector 1. The directory is deliberately minimal.
    fn container(name: &str, row: [u32; 4], payload: &[u8]) -> Vec<u8> {
        let mut data = b"7FPR".to_vec();
        for word in [1, name.len() as u32 + 1, 0x4e45504f]
            .into_iter()
            .chain(row)
        {
            data.extend(word.to_le_bytes());
        }
        data.extend(name.as_bytes());
        data.resize(512, 0);
        data.extend(payload);
        data
    }

    // Non-resource entries at the next free sector, mirroring container's rows.
    fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut names = Vec::new();
        let mut rows = Vec::new();
        let mut sector = 1u32;
        for (name, payload) in entries {
            let at = names.len() as u32;
            names.extend(name.as_bytes());
            names.push(0);
            for word in [at, sector << 8, payload.len() as u32, 0] {
                rows.extend(word.to_le_bytes());
            }
            sector += (payload.len() as u32).div_ceil(512).max(1);
        }
        assert!(16 + rows.len() + names.len() <= 512);
        let mut data = b"7FPR".to_vec();
        for word in [entries.len() as u32, names.len() as u32, 0x4e45504f] {
            data.extend(word.to_le_bytes());
        }
        data.extend(&rows);
        data.extend(&names);
        data.resize(512, 0);
        for (_, payload) in entries {
            data.extend(*payload);
            if payload.len() % 512 != 0 {
                data.resize(data.len() + 512 - payload.len() % 512, 0);
            }
        }
        data
    }

    #[test]
    fn mods_rpf_shell_is_imported_with_the_vehicle() {
        let vehicles = archive(&[("voyage.yft", b"base"), ("voyage.ytd", b"tex")]);
        let mods = archive(&[
            ("voyage_roof.yft", b"shell"),
            ("voyage_rollcage.yft", b"cage"),
        ]);
        let dlc = archive(&[("vehicles.rpf", &vehicles), ("voyage_mods.rpf", &mods)]);
        let dir = pack(&[("addon/dlc.rpf", &dlc)]);
        let library = dir.path().join("imports");
        let catalog = inspect(&dir.path().join("vehicles.zip")).unwrap();
        assert_eq!(catalog.names(), ["voyage"]);
        catalog.publish(&library, vec!["voyage".into()]).unwrap();
        let folder = library.join("voyage");
        assert!(folder.join("voyage.yft").is_file());
        assert!(folder.join("voyage_roof.yft").is_file());
        assert!(folder.join("voyage_rollcage.yft").is_file());
    }

    #[test]
    fn top_level_mods_rpf_is_imported_with_the_vehicle() {
        let vehicles = archive(&[("voyage.yft", b"base")]);
        let mods = archive(&[("voyage_roof.yft", b"shell")]);
        let dir = pack(&[("vehicles.rpf", &vehicles), ("voyage_mods.rpf", &mods)]);
        let library = dir.path().join("imports");
        let catalog = inspect(&dir.path().join("vehicles.zip")).unwrap();
        assert_eq!(catalog.names(), ["voyage"]);
        catalog.publish(&library, vec!["voyage".into()]).unwrap();
        assert!(library.join("voyage/voyage.yft").is_file());
        assert!(library.join("voyage/voyage_roof.yft").is_file());
    }

    #[test]
    fn loose_vehicle_keeps_a_top_level_mods_rpf_shell() {
        let mods = archive(&[("voyage_roof.yft", b"shell")]);
        let dir = pack(&[
            ("voyage.yft", b"base"),
            ("voyage.ytd", b"tex"),
            ("voyage_mods.rpf", &mods),
        ]);
        let library = dir.path().join("imports");
        let catalog = inspect(&dir.path().join("vehicles.zip")).unwrap();
        assert_eq!(catalog.names(), ["voyage"]);
        catalog.publish(&library, vec!["voyage".into()]).unwrap();
        let folder = library.join("voyage");
        for file in ["voyage.yft", "voyage.ytd", "voyage_roof.yft"] {
            assert!(folder.join(file).is_file(), "{file}");
        }
    }

    #[test]
    fn map_only_rpf_has_specific_error() {
        let map = container("carrier.ymap", [0, 256, 1, 0], b"x");
        let mut job = Import::default();
        job.rpf(&map, 0).unwrap();
        assert!(job.finish().err().unwrap().contains("map placements"));
    }

    #[test]
    fn renamed_nested_addon_wins_and_restores_resource_header() {
        let mut resource = [0; 20];
        resource[7] = 20;
        resource[16..].copy_from_slice(b"body");
        let inner = container(
            "CAR.YFT",
            [0xffff0000, 0x800001ff, 0xa0000001, 0x20000002],
            &resource,
        );
        let outer = container("models.rpf", [0, 256, inner.len() as u32, 0], &inner);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pack.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        for (name, bytes) in [
            ("replace/other.yft", &b"skip"[..]),
            ("addon/custom.RPF", &outer[..]),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        drop(zip.finish().unwrap());
        assert_eq!(extract(&path, dir.path()).unwrap(), "car");
        let output = fs::read(dir.path().join("car/car.yft")).unwrap();
        assert_eq!(&output[..4], b"RSC7");
        assert_eq!(word(&output, 4), 162);
        assert_eq!(word(&output, 8), 0xa0000001);
        assert_eq!(word(&output, 12), 0x20000002);
        assert_eq!(&output[16..], b"body");
        assert!(!dir.path().join("car/other.yft").exists());
    }

    #[test]
    fn rejects_invalid_ranges_and_encrypted_tables() {
        let data = container("cars.rpf", [0, 256, 10, 0], &[0; 10]);
        for len in [0, 15, 31, 35, 521] {
            assert!(Import::default().rpf(&data[..len], 0).is_err());
        }
        let mut encrypted = data;
        encrypted[12..16].fill(255);
        assert!(Import::default()
            .rpf(&encrypted, 0)
            .unwrap_err()
            .contains("unencrypted"));
    }
}
