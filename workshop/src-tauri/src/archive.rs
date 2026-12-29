//! Read loose assets and open GTA V RPF7 archives. No external unpacker.
#[path = "../../../shared/body_kit.rs"]
mod body_kit;
#[path = "../../../shared/roof.rs"]
mod roof;
use super::{err, safe, time_machine as dmc, Result, LIMIT};
use flate2::read::DeflateDecoder;
use sevenz_rust2::{ArchiveReader, Password};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Cursor, Read, Seek, Write},
    path::{Path, PathBuf},
};

const MAX_FILES: usize = 4096;
const MAX_ENGINE_BYTES: usize = 32 * 1024 * 1024;
const MAX_NESTED_ENTRIES: usize = 65_536;

// Keep the original recordings and both GTA V routing tables together. These
// are import sources only. They cannot be mounted as GTA VI sound records.
const AUDIO_SUFFIXES: [&str; 4] = [".awc", "_npc.awc", "_game.dat151.rel", "_sounds.dat54.rel"];

fn audio_source(name: &str) -> bool {
    AUDIO_SUFFIXES.iter().any(|suffix| name.ends_with(suffix))
}

fn model_field(model: &str, meta: Option<&&[u8]>, field: &str) -> String {
    let Some(doc) = meta.and_then(|data| std::str::from_utf8(data).ok())
        .and_then(|text| roxmltree::Document::parse(text).ok()) else {
        return String::new();
    };
    let Some(row) = doc.descendants().find(|n| n.has_tag_name("Item") && n.children()
        .any(|c| c.has_tag_name("modelName") && c.text().is_some_and(|s| s.trim().eq_ignore_ascii_case(model)))) else {
        return String::new();
    };
    row.children().find(|n| n.has_tag_name(field))
        .and_then(|n| n.text())
        .map(str::trim).unwrap_or_default().to_ascii_lowercase()
}

fn asset(name: &str) -> bool {
    [".yft", ".ytd", ".ycd", ".meta", ".gxt2"].iter().any(|s| name.ends_with(s))
        || audio_source(name)
}

fn wanted(name: &str) -> bool {
    asset(name) || name.ends_with(".rpf")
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
    // Names only. A nested archive can fail after publishing several entries.
    inserted: Vec<(Option<String>, String)>,
    size: u64,
}
impl Assets {
    // Language archives commonly all contain a file named global.gxt2.
    // Preserve their precedence without trusting the archive as a path.
    fn add_asset(&mut self, container: &str, name: String, data: Vec<u8>) -> Result<()> {
        if audio_source(&name) {
            let header: &[u8] = if name.ends_with(".awc") {
                b"ADAT"
            } else if name.ends_with(".dat151.rel") {
                &[151, 0, 0, 0]
            } else {
                &[54, 0, 0, 0]
            };
            if !safe(&name) || !data.starts_with(header) || data.len() > MAX_ENGINE_BYTES
                || self.files.contains_key(&name) {
                return Ok(());
            }
        }
        if name.ends_with(".gxt2") {
            let lower = container.to_ascii_lowercase();
            let rank = if lower.contains("american") || lower.contains("english") {
                0
            } else if lower.contains("lang/") || lower.ends_with("dlc.rpf") { 2 } else { 1 };
            let file = format!("labels-{rank}-{:04}.gxt2", self.files.len());
            return self.add(file, data);
        }
        self.add(name, data)
    }

    fn rollback(&mut self, checkpoint: usize) {
        for (owner, name) in self.inserted.drain(checkpoint..) {
            let files = match owner {
                Some(key) => self.attachments.get_mut(&key).unwrap(),
                None => &mut self.files,
            };
            if let Some(data) = files.remove(&name) {
                self.size -= data.len() as u64;
            }
        }
    }

    fn add(&mut self, name: String, data: Vec<u8>) -> Result<()> {
        self.size += data.len() as u64;
        if self.size > LIMIT || self.inserted.len() >= MAX_FILES {
            return Err("Too many extracted assets.".into());
        }
        if !safe(&name) || self.files.contains_key(&name) {
            return Err(format!("Unsafe or duplicate asset name — {name}"));
        }
        self.inserted.push((None, name.clone()));
        self.files.insert(name, data);
        Ok(())
    }

    fn add_attachment(&mut self, base: &str, name: String, data: Vec<u8>) -> Result<()> {
        self.size += data.len() as u64;
        let count = self.inserted.len();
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
        self.inserted.push((Some(base.to_owned()), name.clone()));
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

fn extract_tag_texts(slice: &str, tag: &str, out: &mut BTreeSet<String>) {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut rest = slice;
    while let Some(start) = rest.find(&open) {
        let after_open = &rest[start + open.len()..];
        let Some(end) = after_open.find(&close) else { break };
        let value = after_open[..end].trim().to_ascii_lowercase();
        if !value.is_empty() {
            out.insert(value);
        }
        rest = &after_open[end + close.len()..];
    }
}

fn parse_carcols_mod_names(bytes: &[u8]) -> BTreeSet<String> {
    let text = String::from_utf8_lossy(bytes);
    let mut stripped = String::with_capacity(text.len());
    let mut rest = text.trim_start_matches('\u{feff}');
    while let Some(start) = rest.find("<!--") {
        stripped.push_str(&rest[..start]);
        if let Some(end) = rest[start + 4..].find("-->") {
            rest = &rest[start + 4 + end + 3..];
        } else {
            rest = "";
            break;
        }
    }
    stripped.push_str(rest);

    let mut out = BTreeSet::new();
    for section in ["visibleMods", "linkMods"] {
        let open = format!("<{section}>");
        let close = format!("</{section}>");
        let mut s = stripped.as_str();
        while let Some(start) = s.find(&open) {
            let after_open = &s[start + open.len()..];
            let Some(end) = after_open.find(&close) else { break };
            extract_tag_texts(&after_open[..end], "modelName", &mut out);
            s = &after_open[end + close.len()..];
        }
    }
    let mut s = stripped.as_str();
    while let Some(start) = s.find("<linkedModels>") {
        let after_open = &s[start + "<linkedModels>".len()..];
        let Some(end) = after_open.find("</linkedModels>") else { break };
        extract_tag_texts(&after_open[..end], "Item", &mut out);
        s = &after_open[end + "</linkedModels>".len()..];
    }
    out
}

fn carcols_kit_parts(model: &str, variations: &[u8], carcols: &[u8]) -> BTreeSet<String> {
    let mut kits = BTreeSet::new();
    if let Ok(text) = std::str::from_utf8(variations) {
        if let Ok(doc) = roxmltree::Document::parse(text) {
            for item in doc.descendants().filter(|n| n.has_tag_name("Item")) {
                let Some(m) = item
                    .children()
                    .find(|n| n.has_tag_name("modelName"))
                    .and_then(|n| n.text())
                else {
                    continue;
                };
                if !m.trim().eq_ignore_ascii_case(model) {
                    continue;
                }
                if let Some(knode) = item.children().find(|n| n.has_tag_name("kits")) {
                    for k in knode.descendants().filter(|n| n.has_tag_name("Item")) {
                        if let Some(t) = k.text().map(str::trim).filter(|t| !t.is_empty()) {
                            kits.insert(t.to_ascii_lowercase());
                        }
                    }
                }
            }
        }
    }
    if kits.is_empty() {
        return BTreeSet::new();
    }
    let mut out = BTreeSet::new();
    let Ok(text) = std::str::from_utf8(carcols) else {
        return out;
    };
    let Ok(doc) = roxmltree::Document::parse(text) else {
        return out;
    };
    for kit in doc.descendants().filter(|n| n.has_tag_name("Item")) {
        let Some(kname) = kit
            .children()
            .find(|n| n.has_tag_name("kitName"))
            .and_then(|n| n.text())
            .map(|s| s.trim().to_ascii_lowercase())
        else {
            continue;
        };
        if !kits.is_empty() && !kits.contains(&kname) {
            continue;
        }
        for section in ["visibleMods", "linkMods"] {
            if let Some(sec) = kit.children().find(|n| n.has_tag_name(section)) {
                for node in sec.descendants() {
                    if node.has_tag_name("modelName") || node.parent().is_some_and(|p| p.has_tag_name("linkedModels")) && node.has_tag_name("Item") {
                        if let Some(t) = node.text().map(str::trim).filter(|t| !t.is_empty()) {
                            out.insert(t.to_ascii_lowercase());
                        }
                    }
                }
            }
        }
    }
    out
}

// Scope identical metadata names to their source folder or top-level DLC.
// Archive paths are only keys here, never filesystem destinations.
#[derive(Default)]
struct Package {
    groups: BTreeMap<String, Assets>,
    models: BTreeMap<String, String>,
    mod_parts: BTreeSet<String>,
}

impl Package {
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
        if self.models.len() > 1 {
            let mut mod_names = BTreeSet::new();
            for group in self.groups.values() {
                if let Some(bytes) = group.files.get("carcols.meta") {
                    mod_names.extend(parse_carcols_mod_names(bytes));
                }
            }
            if !mod_names.is_empty() {
                for name in self.models.keys().cloned().collect::<Vec<_>>() {
                    if mod_names.contains(&name) {
                        self.models.remove(&name);
                        self.mod_parts.insert(name);
                    }
                }
            }
        }
        self.keep_loose_props();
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

    /// Some cars ship loose props, such as air fresheners, beside their body. A model is one of these when a car in the
    /// same folder is in vehicles.meta, the model is not, and it has no textures or high detail file of its own.
    fn keep_loose_props(&mut self) {
        let mut declared = BTreeSet::new();
        for bytes in self.groups.values().filter_map(|g| g.files.get("vehicles.meta")) {
            extract_tag_texts(&String::from_utf8_lossy(bytes), "modelName", &mut declared);
        }
        let cars: BTreeSet<_> = self.models.iter()
            .filter(|(name, _)| declared.contains(*name))
            .map(|(_, scope)| scope.clone()).collect();
        let props: Vec<_> = self.models.iter()
            .filter(|(name, scope)| {
                let files = &self.groups[*scope].files;
                cars.contains(*scope) && !declared.contains(*name)
                    && ![".ytd", "+hi.ytd", "_hi.yft"].iter().any(|end| files.contains_key(&format!("{name}{end}")))
            })
            .map(|(name, _)| name.clone()).collect();
        for name in props {
            self.models.remove(&name);
            self.mod_parts.insert(name);
        }
    }

    fn files(&self, name: &str) -> Result<BTreeMap<&str, &[u8]>> {
        let scope = self.models.get(name).ok_or("Unknown vehicle selection.")?;
        let mut files = BTreeMap::new();
        let mut attachments = Vec::new();
        let mut animations = Vec::new();
        for (folder, group) in &self.groups {
            // Include shared data folders and tuning-only folders, but never take a sibling vehicle's metadata.
            if folder != scope
                && group
                    .files
                    .keys()
                    .filter_map(|f| model(f))
                    .any(|m| !self.mod_parts.contains(m))
            {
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
            attachments.extend(&group.attachments);
            for (file, bytes) in &group.files {
                if model(file).is_some_and(|owner| owner != name && !self.mod_parts.contains(owner)) {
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
                if file.ends_with(".ycd") {
                    animations.push((file.as_str(), bytes.as_slice()));
                    continue;
                }
                if (file.ends_with(".gxt2") || audio_source(file)) && files.contains_key(file.as_str()) {
                    continue;
                }
                if files.insert(file.as_str(), bytes.as_slice()).is_some() {
                    return Err(format!("Ambiguous shared asset: {file}"));
                }
            }
        }
        if !animations.is_empty() {
            let dict = model_field(name, files.get("vehicles.meta"), "animConvRoofDictName");
            let wanted = roof::dictionaries(name, &dict);
            for (file, bytes) in animations {
                if wanted.iter().any(|s| s == file) && files.insert(file, bytes).is_some() {
                    return Err(format!("Ambiguous roof animation: {file}"));
                }
            }
        }
        if files.keys().any(|file| audio_source(file)) {
            let audio = model_field(name, files.get("vehicles.meta"), "audioNameHash");
            let key = if safe(&audio) && audio != "null" { audio.as_str() } else { name };
            files.retain(|file, _| !audio_source(file) ||
                file.strip_prefix(key).is_some_and(|suffix| AUDIO_SUFFIXES.contains(&suffix)));
        }
        if !attachments.is_empty() {
            let variations = files.get("carvariations.meta").copied().unwrap_or_default();
            let carcols = files.get("carcols.meta").copied().unwrap_or_default();
            let declared = body_kit::body_parts(name, variations, carcols);
            let kit_parts = carcols_kit_parts(name, variations, carcols);
            for (owner, parts) in attachments {
                for (file, bytes) in parts {
                    let stem = file.strip_suffix(".yft").unwrap_or(file);
                    if owner != name && !declared.values().any(|part| part == file) && !kit_parts.contains(stem) {
                        continue;
                    }
                    if files.insert(file.as_str(), bytes.as_slice()).is_some() {
                        return Err(format!("Ambiguous shared asset: {file}"));
                    }
                }
            }
        }
        Ok(files)
    }
}

// Each ZIP has its own DLC precedence, tuning parts and shared metadata.
// Selection and publication limits still apply to the entire drop.
#[derive(Default)]
pub(super) struct Catalog {
    packages: Vec<Package>,
    models: BTreeMap<String, usize>,
}

impl Catalog {
    fn add(&mut self, package: Package) -> Result<()> {
        if package.models.is_empty() {
            return Ok(());
        }
        for name in package.models.keys() {
            if self.models.insert(name.clone(), self.packages.len()).is_some() {
                return Err(format!("Multiple versions of {name} found in different archives."));
            }
        }
        self.packages.push(package);
        Ok(())
    }

    pub(super) fn names(&self) -> Vec<String> {
        self.models.keys().cloned().collect()
    }

    fn files(&self, name: &str) -> Result<BTreeMap<&str, &[u8]>> {
        let index = self.models.get(name).ok_or("Unknown vehicle selection.")?;
        self.packages[*index].files(name)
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
            let kit = name == "dmc12" && files.contains_key(dmc::PACK);
            if kit { fs::create_dir(dir.join("bttf-kit")).map_err(err)?; }
            for (file, bytes) in files {
                let parent = if kit && dmc::PARTS.contains(&file) { dir.join("bttf-kit") } else { dir.clone() };
                fs::File::create_new(parent.join(file))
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

// A bad payload can be skipped. Path, duplicate and budget violations must
// still stop the whole import, even if another vehicle has already been found.
#[derive(Debug)]
enum RpfError {
    Unreadable(String),
    Fatal(String),
}

impl From<&str> for RpfError {
    fn from(message: &str) -> Self {
        Self::Unreadable(message.into())
    }
}

#[derive(Default)]
struct Sources {
    dmc_scope: Option<String>,
    sounds: BTreeMap<&'static str, Vec<u8>>,
    loose: Package,
    addons: Package,
}

#[derive(Default)]
struct Import {
    reading_dmc: bool,
    sources: Sources,
    catalog: Catalog,
    entries: usize,
    packed: Assets,
    packed_bytes: u64,
    outer_bytes: u64,
    expanded: u64,
    records: usize,
    has_map: bool,
    first_unreadable: Option<String>,
}
fn dmc_sound(raw: &str) -> Option<&'static str> {
    let path = raw.replace('\\', "/").to_ascii_lowercase();
    let (_, sound) = path.rsplit_once("content/scripts/backtothefuturev/sounds/")?;
    dmc::SOUNDS.into_iter().find(|s| s.eq_ignore_ascii_case(sound))
}

fn dmc_entry(container: &str, name: &str) -> bool {
    match container {
        "dlc.rpf" => matches!(name, "vehicles.rpf" | "bttf_mods.rpf" | "bttf2_mods.rpf" |
            "carcols.meta" | "carvariations.meta" | "handling.meta" | "vehicles.meta"),
        "vehicles.rpf" => matches!(name, "dmc12.yft" | "dmc12_hi.yft") || name.ends_with(".ytd"),
        "bttf_mods.rpf" | "bttf2_mods.rpf" => dmc::PARTS.contains(&name),
        _ => false,
    }
}

impl Import {
    fn skip(&mut self, name: &str, reason: impl std::fmt::Display) {
        self.first_unreadable
            .get_or_insert_with(|| format!("{name} — {reason}"));
    }

    fn select(&mut self, raw: &str, size: u64) -> Result<Option<String>> {
        let name = base(raw)?;
        self.has_map |= name.ends_with(".ymap");
        if (!wanted(&name) && !name.ends_with(".zip") && !name.ends_with(".oiv")
            && !(name.ends_with(".wav") && size < 3_000_000 && dmc_sound(raw).is_some()))
            || (audio_source(&name) && (size == 0 || size > MAX_ENGINE_BYTES as u64)) {
            return Ok(None);
        }
        if size > LIMIT - self.outer_bytes {
            return Err("Selected archive files exceed 1 GiB.".into());
        }
        self.outer_bytes += size;
        Ok(Some(name))
    }

    fn entry(&mut self, raw: &str, size: u64, reader: &mut dyn Read) -> Result<()> {
        let Some(name) = self.select(raw, size)? else {
            return Ok(());
        };
        let data = read_exact_size(reader, size)?;
        self.ingest(raw, name, data)
    }

    fn ingest(&mut self, raw: &str, name: String, data: Vec<u8>) -> Result<()> {
        if name.ends_with(".wav") {
            if let Some(sound) = dmc_sound(raw) {
                if self.sources.sounds.insert(sound, data).is_some() {
                    return Err("Duplicate time machine sound.".into());
                }
            }
            return Ok(());
        }
        if name.ends_with(".zip") || name.ends_with(".oiv") {
            let zip = match zip::ZipArchive::new(Cursor::new(data)) {
                Ok(zip) => zip,
                Err(e) => {
                    self.skip(raw, e);
                    return Ok(());
                }
            };
            // Only isolate the files. Never reset expansion or entry counters.
            let outer = std::mem::take(&mut self.sources);
            let result = if name.ends_with(".oiv") {
                read_oiv(zip, self)
            } else {
                read_zip(zip, self, true)
            };
            result.map_err(|e| format!("{raw} — {e}"))?;
            let inner = std::mem::replace(&mut self.sources, outer);
            return self.catalog.add(inner.index()?);
        }
        if name.ends_with(".rpf") {
            // Discard partial results from a failed DLC without refunding its
            // entries or expanded bytes against the archive-wide limits.
            let time_machine = name == "dlc.rpf" && data.len() == 275832320
                && dmc::checksum(&data) == "a57eecea1bbe54508ec1e8d45c7aa1f1aed0afabb8901516a579ee29f321d921";
            self.reading_dmc = time_machine;
            let result = self.rpf_named(&data, 0, &name);
            self.reading_dmc = false;
            if time_machine && result.is_ok() {
                self.sources.dmc_scope = Some(raw.replace('\\', "/").to_ascii_lowercase());
            }
            let packed = std::mem::take(&mut self.packed);
            match result {
                Ok(()) => {}
                Err(RpfError::Unreadable(reason)) => {
                    self.skip(raw, reason);
                    return Ok(());
                }
                Err(RpfError::Fatal(reason)) => return Err(format!("{raw} — {reason}")),
            }
            if self
                .sources
                .addons
                .groups
                .insert(raw.replace('\\', "/").to_ascii_lowercase(), packed)
                .is_some()
            {
                return Err("Duplicate RPF path.".into());
            }
            Ok(())
        } else {
            let folder = raw.rsplit_once(['/', '\\']).map_or("", |(dir, _)| dir);
            self.sources
                .loose
                .groups
                .entry(folder.replace('\\', "/").to_ascii_lowercase())
                .or_default()
                .add_asset(raw, name, data)
        }
    }

    #[cfg(test)]
    fn rpf(&mut self, data: &[u8], depth: usize) -> std::result::Result<(), RpfError> {
        self.rpf_named(data, depth, "")
    }

    fn rpf_named(&mut self, data: &[u8], depth: usize, container: &str) -> std::result::Result<(), RpfError> {
        use RpfError::{Fatal, Unreadable};
        if depth > 6 {
            return Err(Fatal("Too many nested RPF archives.".into()));
        }
        if data.len() < 16 || &data[..4] != b"7FPR" {
            return Err("Expected a GTA V RPF7 archive.".into());
        }
        if !matches!(word(data, 12), 0 | 0x4e45504f) {
            return Err("Only unencrypted RPF7 add-ons are supported.".into());
        }
        let count = word(data, 4) as usize;
        if count > MAX_NESTED_ENTRIES - self.records {
            return Err(Fatal("RPF entry limit exceeded.".into()));
        }
        self.records += count;
        let end = 16 + 16 * count;
        let names_end = end + word(data, 8) as usize;
        let names = data.get(end..names_end).ok_or("Truncated RPF directory.")?;
        let start = self.packed.inserted.len();
        let mut skipped = None;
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
            let name = base(&String::from_utf8_lossy(&tail[..len])).map_err(Fatal)?;
            self.has_map |= name.ends_with(".ymap");
            if !wanted(&name) || (self.reading_dmc && !dmc_entry(container, &name)) {
                continue;
            }
            let checkpoint = self.packed.inserted.len();
            let had_map = self.has_map;
            match self.rpf_entry(data, row, names_end, depth, container, &name) {
                Ok(()) => {}
                Err(Unreadable(reason)) if name.ends_with(".rpf") => {
                    // Keep the sibling archives, never a partial child. The import-wide
                    // record, expansion and payload budgets remain charged.
                    self.packed.rollback(checkpoint);
                    self.has_map = had_map;
                    skipped.get_or_insert_with(|| format!("{name} — {reason}"));
                }
                Err(Fatal(reason)) if name.ends_with(".rpf") => {
                    return Err(Fatal(format!("{name} — {reason}")));
                }
                Err(error) => return Err(error),
            }
        }
        if let Some(reason) = skipped {
            if self.packed.inserted.len() == start {
                return Err(Unreadable(reason));
            }
            // Surface the failure if no usable model was found anywhere.
            self.skip(container, reason);
        }
        Ok(())
    }

    fn rpf_entry(
        &mut self,
        data: &[u8],
        row: &[u8],
        names_end: usize,
        depth: usize,
        container: &str,
        name: &str,
    ) -> std::result::Result<(), RpfError> {
        use RpfError::{Fatal, Unreadable};
        let flags = word(row, 4);
        let resource = flags & 0x80000000 != 0;
        let offset = ((flags >> 8) & 0x7fffff) as usize * 512;
        if offset < names_end {
            return Err("RPF entry overlaps its directory.".into());
        }
        let stored = (word(row, 0) >> 16 | (flags & 255) << 16) as usize;
        let mut size = stored;
        let sys = word(row, 8);
        let gfx = word(row, 12);
        // A DLC may mix usable models with unsupported optional sound banks.
        let audio = audio_source(name);
        if audio && (resource || gfx != 0 || sys == 0 || sys as usize > MAX_ENGINE_BYTES) {
            return Ok(());
        }
        if !resource {
            if gfx != 0 {
                return Err(Unreadable(format!(
                    "Encrypted RPF entry {name} is unsupported."
                )));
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
        if audio && data.get(offset..offset + size).is_none() {
            return Ok(());
        }
        let raw = data
            .get(offset..offset + size)
            .ok_or_else(|| Unreadable(format!("Truncated RPF entry {name}")))?;
        if raw.is_empty() {
            return Err(Unreadable(format!("Empty RPF entry {name}")));
        }
        let decoded;
        let bytes = if !resource && stored != 0 {
            if u64::from(sys) > LIMIT - self.expanded {
                return Err(Fatal("RPF expansion exceeds 1 GiB.".into()));
            }
            self.expanded += u64::from(sys);
            decoded = match read_exact_size(&mut DeflateDecoder::new(raw), sys.into()) {
                Ok(bytes) => bytes,
                Err(_) if audio => return Ok(()),
                Err(e) => return Err(Unreadable(e)),
            };
            &decoded[..]
        } else {
            raw
        };
        if name.ends_with(".rpf") {
            self.rpf_named(bytes, depth + 1, name)?;
        } else {
            if bytes.len() as u64 > LIMIT - self.packed_bytes {
                return Err(Fatal("RPF output exceeds 1 GiB.".into()));
            }
            self.packed_bytes += bytes.len() as u64;
            let mut payload = bytes.to_vec();
            if resource {
                if size < 16 {
                    return Err(Unreadable(format!("Truncated resource {name}")));
                }
                let version = ((sys >> 28) << 4) | (gfx >> 28);
                payload[..4].copy_from_slice(b"RSC7");
                payload[4..8].copy_from_slice(&version.to_le_bytes());
                payload[8..12].copy_from_slice(&sys.to_le_bytes());
                payload[12..16].copy_from_slice(&gfx.to_le_bytes());
            }
            if self.reading_dmc && dmc::PARTS.contains(&name) {
                self.packed.add_attachment("dmc12", name.to_owned(), payload).map_err(Fatal)?;
            } else if let Some(owner) = container.strip_suffix("_mods.rpf").filter(|_| !name.ends_with(".ycd")) {
                self.packed.add_attachment(owner, name.to_owned(), payload).map_err(Fatal)?;
            } else {
                self.packed.add_asset(container, name.to_owned(), payload).map_err(Fatal)?;
            }
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Catalog> {
        self.catalog.add(self.sources.index()?)?;
        if self.catalog.models.is_empty() {
            if let Some(reason) = self.first_unreadable {
                return Err(reason);
            }
            if self.has_map {
                return Err("This archive contains map placements (.ymap) but no vehicle model (.yft). Workshop can only import drivable vehicles.".into());
            }
            return Err("No GTA V vehicle YFT was found in this archive.".into());
        }
        Ok(self.catalog)
    }
}

impl Sources {
    fn index(mut self) -> Result<Package> {
        if let Some(scope) = self.dmc_scope {
            let assets = self.addons.groups.get_mut(&scope).ok_or("Missing time machine DLC")?;
            if !dmc::PARTS.iter().all(|&f| assets.attachments.get("dmc12").is_some_and(|p| p.contains_key(f))) {
                return Err("Incomplete DeLorean kit. Import the original BTTFV 2.3.2 OIV.".into());
            }
            let mut pack = Vec::new();
            for sound in dmc::SOUNDS {
                let data = self.sounds.remove(sound).ok_or("Missing time machine sounds. Drop the complete BTTFV 2.3.2 OIV.")?;
                pack.extend((data.len() as u32).to_le_bytes());
                pack.extend(data);
            }
            if !dmc::valid_pack(&pack) {return Err("Unexpected BTTFV 2.3.2 sound files.".into())}
            assets.add(dmc::PACK.to_string(), pack)?;
        }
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
        Ok(self.loose)
    }
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn ytd_model(file: &str) -> Option<&str> {
    let stem = file.strip_suffix(".ytd")?;
    Some(
        stem.strip_suffix("+hi")
            .or_else(|| stem.strip_suffix("_hi"))
            .unwrap_or(stem),
    )
}

fn oiv_model(file: &str) -> Option<&str> {
    model(file).or_else(|| ytd_model(file))
}

// One declared `<add>` after normalising separators.
struct OivEntry {
    source: String,
    target: String,
}

// `<add source="guid\file" target="\path\file">`, last target basename wins.
fn oiv_plan(xml: &str) -> Result<Vec<OivEntry>> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| format!("assembly.xml — {e}"))?;
    let mut by_base: BTreeMap<String, OivEntry> = BTreeMap::new();
    for node in doc.descendants().filter(|n| n.has_tag_name("add")) {
        let Some(source) = node.attribute("source") else { continue };
        let source = source.replace('\\', "/");
        let source = source.trim_start_matches('/');
        let source = source
            .strip_prefix("content/")
            .or_else(|| source.strip_prefix("CONTENT/"))
            .unwrap_or(source)
            .to_string();
        let target = node.attribute("target").unwrap_or(&source).replace('\\', "/");
        let target = target.trim_start_matches('/').to_string();
        let base = base(&target)?;
        if base.is_empty() {
            continue;
        }
        by_base.insert(base, OivEntry { source, target });
    }
    if by_base.is_empty() {
        return Err("assembly.xml has no add entries.".into());
    }
    Ok(by_base.into_values().collect())
}

fn oiv_folder(name: &str) -> String {
    match oiv_model(name) {
        Some(model) => format!("oiv/{model}"),
        None => "oiv/shared".to_string(),
    }
}

fn read_oiv<R: Read + Seek>(mut zip: zip::ZipArchive<R>, job: &mut Import) -> Result<()> {
    if zip.len() > MAX_FILES - job.entries {
        return Err("Too many ZIP entries.".into());
    }
    job.entries += zip.len();
    let mut assembly = None;
    for i in 0..zip.len() {
        let raw = zip
            .name_for_index(i)
            .ok_or("Missing ZIP entry name")?
            .replace('\\', "/")
            .to_ascii_lowercase();
        if raw == "assembly.xml" || raw.ends_with("/assembly.xml") {
            assembly = Some(i);
            break;
        }
    }
    let index = assembly.ok_or("OIV package has no assembly.xml")?;
    let text = {
        let mut entry = zip.by_index(index).map_err(err)?;
        if entry.size() > 8 * 1024 * 1024 {
            return Err("assembly.xml is too large.".into());
        }
        let mut text = String::new();
        entry.read_to_string(&mut text).map_err(err)?;
        text
    };
    let mut by_source: BTreeMap<String, OivEntry> = BTreeMap::new();
    for entry in oiv_plan(&text)? {
        by_source.insert(entry.source.to_ascii_lowercase(), entry);
    }
    for i in 0..zip.len() {
        if i == index {
            continue;
        }
        let raw = zip
            .name_for_index(i)
            .ok_or("Missing ZIP entry name")?
            .to_owned();
        let lower = raw.replace('\\', "/").to_ascii_lowercase();
        let Some(source) = lower.strip_prefix("content/") else {
            continue;
        };
        let Some(entry) = by_source.get(source) else {
            continue;
        };
        let zip_entry = match zip.by_index_raw(i) {
            Ok(entry) => entry,
            Err(e) => {
                base(&raw)?;
                job.skip(&raw, e);
                continue;
            }
        };
        if zip_entry.is_symlink() {
            return Err("Archive links are unsupported.".into());
        }
        if zip_entry.is_dir() {
            continue;
        }
        let size = zip_entry.size();
        drop(zip_entry);
        let name = base(&entry.target)?;
        if !wanted(&name) || name.ends_with(".rpf") {
            continue;
        }
        let Some(name) = job.select(&format!("oiv/{name}"), size)? else {
            continue;
        };
        let data = zip
            .by_index(i)
            .map_err(err)
            .and_then(|mut zip_entry| read_exact_size(&mut zip_entry, size));
        match data {
            Ok(data) => {
                job.sources
                    .loose
                    .groups
                    .entry(oiv_folder(&name))
                    .or_default()
                    .add_asset(&raw, name, data)?;
            }
            Err(reason) => job.skip(&raw, reason),
        }
    }
    Ok(())
}

fn read_zip<R: Read + Seek>(
    mut zip: zip::ZipArchive<R>,
    job: &mut Import,
    nested: bool,
) -> Result<()> {
    if zip.len() > MAX_FILES - job.entries {
        return Err("Too many ZIP entries.".into());
    }
    job.entries += zip.len();
    for i in 0..zip.len() {
        // Check paths, link types and sizes before opening a decoder.
        let raw = zip
            .name_for_index(i)
            .ok_or("Missing ZIP entry name.")?
            .to_owned();
        let entry = match zip.by_index_raw(i) {
            Ok(entry) => entry,
            Err(e) => {
                base(&raw)?;
                job.skip(&raw, e);
                continue;
            }
        };
        if entry.is_symlink() {
            return Err("Archive links are unsupported.".into());
        }
        if entry.is_dir() {
            continue;
        }
        let size = entry.size();
        drop(entry);
        if nested && (base(&raw)?.ends_with(".zip") || base(&raw)?.ends_with(".oiv")) {
            job.skip(&raw, "Only one level of nested ZIP files is supported.");
            continue;
        }
        let Some(name) = job.select(&raw, size)? else {
            continue;
        };
        let data = zip
            .by_index(i)
            .map_err(err)
            .and_then(|mut entry| read_exact_size(&mut entry, size));
        match data {
            Ok(data) => job.ingest(&raw, name, data)?,
            Err(reason) => job.skip(&raw, reason),
        }
    }
    Ok(())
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
        "zip" => read_zip(zip::ZipArchive::new(file).map_err(err)?, &mut job, false)?,
        "oiv" => read_oiv(zip::ZipArchive::new(file).map_err(err)?, &mut job)?,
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
            job.entries = entries.len();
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
            let mut total = 0;
            while let Some(file) = reader.read_header().map_err(err)? {
                let header = file.entry();
                job.entries += 1;
                let size = header.unpacked_size;
                if job.entries > MAX_FILES || size > LIMIT - total {
                    return Err("RAR exceeds 4096 entries or 1 GiB unpacked.".into());
                }
                total += size;
                if header.is_encrypted() || header.is_split() {
                    return Err("Password-protected or split RAR entries are unsupported.".into());
                }
                let raw = header.filename.to_string_lossy().into_owned();
                if header.is_directory() {
                    base(&raw)?;
                    reader = file.skip().map_err(err)?;
                    continue;
                }
                let Some(name) = job.select(&raw, size)? else {
                    reader = file.skip().map_err(err)?;
                    continue;
                };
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

fn is_archive(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "zip" | "oiv" | "7z" | "rar"
    )
}

fn collect_path(
    path: &Path,
    label: &str,
    depth: usize,
    walked: &mut usize,
    job: &mut Import,
) -> Result<()> {
    if depth > 16 {
        return Err("Folder nesting is too deep.".into());
    }
    let meta = fs::symlink_metadata(path).map_err(err)?;
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    if meta.is_file() {
        *walked += 1;
        if *walked > MAX_FILES * 4 {
            return Err("Too many files selected.".into());
        }
        let lower = label.to_ascii_lowercase();
        if !asset(&lower) && !lower.ends_with(".rpf") && !lower.ends_with(".ymap") {
            return Ok(());
        }
        let mut file = fs::File::open(path).map_err(err)?;
        return job.entry(label, meta.len(), &mut file);
    }
    if meta.is_dir() {
        for entry in fs::read_dir(path).map_err(err)? {
            let entry = entry.map_err(err)?;
            let name = entry.file_name();
            let name = name.to_str().ok_or("Invalid file name.")?;
            let child = if label.is_empty() {
                name.to_owned()
            } else {
                format!("{label}/{name}")
            };
            collect_path(&entry.path(), &child, depth + 1, walked, job)?;
        }
    }
    Ok(())
}

pub(super) fn inspect_paths(paths: &[PathBuf]) -> Result<Catalog> {
    if paths.is_empty() {
        return Err("No files selected.".into());
    }
    if paths.len() == 1 && paths[0].is_file() && is_archive(&paths[0]) {
        return inspect(&paths[0]);
    }
    if paths.iter().any(|p| p.is_file() && is_archive(p)) {
        return Err("Drop one ZIP, OIV, 7z or RAR archive at a time.".into());
    }
    let mut job = Import::default();
    let mut walked = 0;
    for path in paths {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("Invalid file name.")?;
        collect_path(path, name, 0, &mut walked, &mut job)?;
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

    #[test]
    fn time_machine_import_uses_only_known_paths() {
        assert_eq!(dmc_sound("content/scripts/BackToTheFutureV/Sounds/general/keypad/1.wav"), Some("general/keypad/1.wav"));
        assert!(dmc_sound("other/1.wav").is_none());
        assert!(!dmc_entry("vehicles.rpf","dmc_debug.yft"));
        assert!(!dmc_entry("bttf_mods.rpf","bttf_extra.yft"));
        assert!(dmc_entry("bttf2_mods.rpf","bttf2_underbody.yft"));
        assert!(!dmc::valid_pack(b"modified"));
    }

    #[test]
    #[ignore = "requires the original WORKSHOP_DMC_ARCHIVE"]
    fn import_time_machine() {
        let path = PathBuf::from(std::env::var_os("WORKSHOP_DMC_ARCHIVE").unwrap());
        let temp = tempfile::tempdir().unwrap();
        let library = std::env::var_os("WORKSHOP_DMC_TEST_IMPORTS").map(PathBuf::from).unwrap_or_else(||temp.path().to_owned());
        let catalog = inspect_paths(&[path]).unwrap();
        assert_eq!(catalog.names(), ["dmc12"]);
        catalog.publish(&library,vec!["dmc12".into()]).unwrap();
        let dir=library.join("dmc12");
        assert!(dmc::valid_pack(&fs::read(dir.join(dmc::PACK)).unwrap()));
        for part in dmc::PARTS {assert!(dir.join("bttf-kit").join(part).is_file());}
        assert!(dir.join("dmc12_hi.yft").is_file());
        assert!(dir.join("bttf_textures2.ytd").is_file());
        assert_eq!(fs::read_dir(dir.join("bttf-kit")).unwrap().count(),12);
    }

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
    fn nested_zips_keep_dlc_and_loose_vehicles_separate() {
        let dlc = nested(&[("coupe.yft", b"coupe"), ("vehicles.meta", b"coupe data")]);
        let a = pack(&[("dlc.rpf", &dlc)]);
        let b = pack(&[("stream/van.yft", b"van"), ("data/vehicles.meta", b"van data")]);
        let bundle = pack(&[
            ("truck.yft", b"truck"),
            ("cars/a.ZIP", &fs::read(a.path().join("vehicles.zip")).unwrap()),
            ("cars/b.zip", &fs::read(b.path().join("vehicles.zip")).unwrap()),
            ("vehicles.meta", b"truck data"),
            ("bad.zip", b"broken"),
        ]);
        let catalog = inspect(&bundle.path().join("vehicles.zip")).unwrap();
        assert_eq!(catalog.names(), ["coupe", "truck", "van"]);
        for name in ["coupe", "truck", "van"] {
            let files = catalog.files(name).unwrap();
            assert_eq!(files["vehicles.meta"], format!("{name} data").as_bytes());
        }
        catalog.publish(bundle.path(), vec!["van".into()]).unwrap();
        assert_eq!(fs::read(bundle.path().join("van/van.yft")).unwrap(), b"van");
        assert!(!bundle.path().join("coupe").exists());
    }

    #[test]
    fn nested_zip_rejects_duplicate_models_and_unsafe_paths() {
        let dir = pack(&[("car.yft", b"body")]);
        let inner = fs::read(dir.path().join("vehicles.zip")).unwrap();
        let duplicate = pack(&[("a.zip", &inner), ("b.zip", &inner)]);
        let path = duplicate.path().join("vehicles.zip");
        assert!(inspect(&path).err().unwrap().contains("Multiple versions of car"));
        let unsafe_zip = pack(&[("../car.yft", b"body")]);
        let bad = fs::read(unsafe_zip.path().join("vehicles.zip")).unwrap();
        let bundle = pack(&[("ok.zip", &inner), ("bad.zip", &bad)]);
        assert!(inspect(&bundle.path().join("vehicles.zip")).err().unwrap().contains("Unsafe"));
    }

    #[test]
    fn nested_zips_share_limits_and_stop_at_one_level() {
        let dir = pack(&[("car.yft", b"body")]);
        let inner = fs::read(dir.path().join("vehicles.zip")).unwrap();
        let mut job = Import { entries: MAX_FILES, ..Import::default() };
        assert!(job.ingest("a.zip", "a.zip".into(), inner.clone()).unwrap_err().contains("entries"));
        let mut job = Import { outer_bytes: LIMIT - 3, ..Import::default() };
        assert!(job.ingest("b.zip", "b.zip".into(), inner.clone()).unwrap_err().contains("1 GiB"));
        let middle = pack(&[("inner.zip", &inner)]);
        let outer = pack(&[("middle.zip", &fs::read(middle.path().join("vehicles.zip")).unwrap())]);
        assert!(inspect(&outer.path().join("vehicles.zip")).err().unwrap().contains("one level"));
    }

    #[test]
    fn oiv_plan_follows_targets_and_last_wins() {
        let xml = r#"<assembly><archive path="a"><archive path="b">
            <add source="111\blista2.yft" target="\x64\levels\gta5\vehicles.rpf\blista2.yft"/>
            <add source="222\blista2.ytd" target="\x64\levels\gta5\vehicles.rpf\blista2.ytd"/>
            <add source="333\blista2.yft" target="\x64\levels\gta5\vehicles.rpf\blista2.yft"/>
            <add source="444\blista2+hi.ytd" target="\x64\levels\gta5\vehicles.rpf\blista2+hi.ytd"/>
            <add source="555\vehicles.meta"/>
        </archive></archive></assembly>"#;
        let plan = oiv_plan(xml).unwrap();
        assert_eq!(plan.len(), 4);
        assert!(plan.iter().any(|e| e.source == "333/blista2.yft"));
        assert!(!plan.iter().any(|e| e.source == "111/blista2.yft"));
        assert_eq!(oiv_model("blista2_hi.yft"), Some("blista2"));
        assert_eq!(oiv_model("blista2+hi.ytd"), Some("blista2"));
        assert_eq!(oiv_folder("blista2.yft"), "oiv/blista2");
        assert_eq!(oiv_folder("vehicles.meta"), "oiv/shared");
    }

    #[test]
    fn oiv_import_groups_files_by_target_model() {
        let xml = r#"<assembly><archive path="\x64\levels\gta5\vehicles.rpf">
            <add source="111\blista2.yft" target="\x64\levels\gta5\vehicles.rpf\blista2.yft"/>
            <add source="222\blista2.ytd" target="\x64\levels\gta5\vehicles.rpf\blista2.ytd"/>
            <add source="333\blista2_hi.yft" target="\x64\levels\gta5\vehicles.rpf\blista2_hi.yft"/>
            <add source="555\vehicles.meta" target="\x64\levels\gta5\vehicles.rpf\vehicles.meta"/>
        </archive></assembly>"#;
        let dir = pack(&[
            ("assembly.xml", xml.as_bytes()),
            ("content/111/blista2.yft", b"body"),
            ("content/222/blista2.ytd", b"texture"),
            ("content/333/blista2_hi.yft", b"body hi"),
            ("content/555/vehicles.meta", b"<root/>"),
            ("icon.png", b"png"),
        ]);
        let bytes = fs::read(dir.path().join("vehicles.zip")).unwrap();
        let mut job = Import::default();
        read_oiv(zip::ZipArchive::new(Cursor::new(bytes)).unwrap(), &mut job).unwrap();
        job.sources.loose.index().unwrap();
        let package = &job.sources.loose;
        assert_eq!(package.models.keys().collect::<Vec<_>>(), ["blista2"]);
        let files = package.files("blista2").unwrap();
        assert!(files.contains_key("blista2.yft"));
        assert!(files.contains_key("blista2.ytd"));
        assert!(files.contains_key("blista2_hi.yft"));
        assert!(files.contains_key("vehicles.meta"));
    }

    #[test]
    #[ignore = "requires Cars/BRAZILIANCARPACK1.0.oiv"]
    fn import_brazilian_car_pack_oiv() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../Cars/BRAZILIANCARPACK1.0.oiv");
        if !path.is_file() {
            return;
        }
        let catalog = inspect_paths(&[path]).unwrap();
        let names = catalog.names();
        for expected in [
            "asea", "bison", "blista2", "oracle", "oracle2", "picador", "prairie", "sadler", "surge",
            "vigero",
        ] {
            assert!(names.iter().any(|name| name == expected), "missing {expected}: {names:?}");
        }
    }

    #[test]
    fn keep_only_the_selected_models_engine_sources() {
        let dir = pack(&[
            ("demo.yft", b"body"),
            ("vehicles.meta", b"<root><Item><modelName>other</modelName><audioNameHash>v6</audioNameHash></Item><Item><modelName>DEMO</modelName><audioNameHash> V8 </audioNameHash></Item></root>"),
            ("v8.awc", b"ADATdata"), ("v8_npc.awc", b"ADATnpc"),
            ("v8_game.dat151.rel", &[151, 0, 0, 0]),
            ("v8_sounds.dat54.rel", &[54, 0, 0, 0]),
            ("v6.awc", b"ADATother"), ("v8_bad.awc", b"ADATother"),
            ("extra.luau", b"script"),
        ]);
        let lib = tempfile::tempdir().unwrap();
        extract(&dir.path().join("vehicles.zip"), lib.path()).unwrap();
        let car = lib.path().join("demo");
        for suffix in AUDIO_SUFFIXES {
            assert!(car.join(format!("v8{suffix}")).exists());
        }
        for ignored in ["extra.luau", "v6.awc", "v8_bad.awc"] {
            assert!(!car.join(ignored).exists());
        }
    }

    #[test]
    fn only_keep_selected_roof_dictionary() {
        let dir = pack(&[
            ("demo.yft", b"body"),
            ("vehicles.meta", b"<root><Item><modelName>other</modelName><animConvRoofDictName>va_other</animConvRoofDictName></Item><Item><modelName>DEMO</modelName><animConvRoofDictName>Custom_Fold</animConvRoofDictName></Item></root>"),
            ("Custom_Fold.YCD", b"animation"), ("va_other.ycd", b"other"), ("va_demo.ycd", b"wrong"),
        ]);
        let lib = tempfile::tempdir().unwrap();
        extract(&dir.path().join("vehicles.zip"), lib.path()).unwrap();
        let car = lib.path().join("demo");
        assert_eq!(std::fs::read(car.join("custom_fold.ycd")).unwrap(), b"animation");
        assert!(!car.join("va_other.ycd").exists());
        assert!(!car.join("va_demo.ycd").exists());
    }

    #[test]
    fn loose_replacement_keeps_matching_animation() {
        let dir = pack(&[("demo.yft", b"body"), ("va_demo.ycd", b"clip"), ("other.ycd", b"other")]);
        let lib = tempfile::tempdir().unwrap();
        extract(&dir.path().join("vehicles.zip"), lib.path()).unwrap();
        assert!(lib.path().join("demo/va_demo.ycd").exists());
        assert!(!lib.path().join("demo/other.ycd").exists());
    }

    #[test]
    fn language_packs_do_not_collide() {
        let mut group = Assets::default();
        for lang in ["frenchdlc.rpf", "americandlc.rpf"] {
            group.add_asset(lang, "global.gxt2".into(), lang.as_bytes().to_vec()).unwrap();
        }
        assert_eq!(group.files.len(), 2);
        assert_eq!(group.files.values().next().unwrap(), b"americandlc.rpf");
    }

    #[test]
    fn add_accepts_plus_but_rejects_duplicates() {
        let mut assets = Assets::default();
        assets.add("blista2+hi.ytd".into(), b"tex".to_vec()).unwrap();
        assert!(assets
            .add("blista2+hi.ytd".into(), b"dup".to_vec())
            .is_err());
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
    #[ignore = "requires a local vehicle RAR in WORKSHOP_TEST_RAR"]
    fn import_vehicle_rar() {
        let path = std::env::var_os("WORKSHOP_TEST_RAR").unwrap();
        let library = tempfile::tempdir().unwrap();
        let catalog = inspect(Path::new(&path)).unwrap();
        let names = catalog.names();
        assert!(!names.is_empty());
        for name in catalog.publish(library.path(), names).unwrap() {
            let folder = library.path().join(&name);
            println!("{name}: {} files", fs::read_dir(&folder).unwrap().count());
            for ext in ["yft", "ytd"] {
                let data = fs::read(folder.join(format!("{name}.{ext}"))).unwrap();
                assert!(data.starts_with(b"RSC7"));
            }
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

    // Standard binary entries, one sector per payload (or more for nested archives).
    fn nested(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut data = b"7FPR".to_vec();
        let mut names = Vec::new();
        let mut rows = Vec::new();
        let mut payload = Vec::new();
        for (name, bytes) in entries {
            let sector = 1 + payload.len() as u32 / 512;
            rows.extend([names.len() as u32, sector << 8, bytes.len() as u32, 0]);
            names.extend(name.as_bytes());
            names.push(0);
            payload.extend_from_slice(bytes);
            payload.resize(payload.len().div_ceil(512) * 512, 0);
        }
        for word in [entries.len() as u32, names.len() as u32, 0x4e45504f].into_iter().chain(rows) {
            data.extend(word.to_le_bytes());
        }
        data.extend(names);
        assert!(data.len() <= 512);
        data.resize(512, 0);
        data.extend(payload);
        data
    }

    #[test]
    fn unreadable_nested_archives_do_not_discard_siblings() {
        let cars = nested(&[("car.yft", b"body"), ("car.ytd", b"paint")]);
        let labels = nested(&[("global.gxt2", b"labels")]);
        let good = ("vehicles.rpf", cars.as_slice());
        let bad = ("americandlc.rpf", b"not an archive".as_slice());
        let other = ("frenchdlc.rpf", labels.as_slice());
        for entries in [[bad, good, other], [good, other, bad]] {
            let dir = pack(&[("dlc.rpf", &nested(&entries))]);
            let path = dir.path().join("vehicles.zip");
            let catalog = inspect(&path).unwrap();
            assert_eq!(catalog.names(), ["car"]);
            let files = catalog.files("car").unwrap();
            assert_eq!(files["car.yft"], b"body");
            assert_eq!(files["car.ytd"], b"paint");
            assert!(files.values().any(|&v| v == b"labels"));
        }
        let dir = pack(&[("dlc.rpf", &nested(&[bad, other]))]);
        let reason = inspect(&dir.path().join("vehicles.zip")).err().unwrap();
        assert!(reason.contains("americandlc.rpf") && reason.contains("RPF7"));
    }

    #[test]
    fn failed_nested_archive_rolls_back_only_its_assets_and_keeps_budgets() {
        let mut broken = nested(&[("ghost.yft", b"partial"), ("bad.ytd", b"x")]);
        broken[32..34].fill(255); // Invalid second name offset.
        let data = nested(&[("car.yft", b"a"), ("optional.rpf", &broken), ("car.ytd", b"b")]);
        let mut job = Import::default();
        job.rpf(&data, 0).unwrap();
        assert!(!job.packed.files.contains_key("ghost.yft"));
        assert_eq!(job.packed.files.len(), 2);
        assert_eq!(job.packed.size, 2);
        assert_eq!(job.packed_bytes, 9);
        assert_eq!(job.records, 5);
    }

    #[test]
    fn nested_path_duplicate_and_budget_errors_are_still_fatal() {
        let mut huge = nested(&[("other.yft", b"x")]);
        huge[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        for bad in [huge, nested(&[("../bad.yft", b"x")]), nested(&[("car.yft", b"x")])] {
            let data = nested(&[("car.yft", b"body"), ("unsafe.rpf", &bad)]);
            assert!(matches!(Import::default().rpf(&data, 0), Err(RpfError::Fatal(_))));
        }
    }

    #[test]
    fn corrupt_zip_member_does_not_block_the_next_vehicle() {
        let dir = pack(&[("bad.yft", b"bad"), ("good.yft", b"ok")]);
        let path = dir.path().join("vehicles.zip");
        // Damage the first local file header, leaving the central directory intact.
        let mut bytes = fs::read(&path).unwrap();
        bytes[0] = 0;
        fs::write(&path, bytes).unwrap();
        assert_eq!(extract(&path, dir.path()).unwrap(), "good");
        assert_eq!(fs::read(dir.path().join("good/good.yft")).unwrap(), b"ok");
    }

    #[test]
    fn mods_rpf_shell_is_imported_with_the_vehicle() {
        let vehicles = nested(&[("voyage.yft", b"base"), ("voyage.ytd", b"tex")]);
        let mods = nested(&[
            ("voyage_roof.yft", b"shell"),
            ("voyage_rollcage.yft", b"cage"),
        ]);
        let dlc = nested(&[("vehicles.rpf", &vehicles), ("voyage_mods.rpf", &mods)]);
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
        let vehicles = nested(&[("voyage.yft", b"base")]);
        let mods = nested(&[("voyage_roof.yft", b"shell")]);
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
        let mods = nested(&[("voyage_roof.yft", b"shell")]);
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
    fn unreadable_mod_archive_rolls_back_partial_attachments() {
        let mut broken = nested(&[("car_roof.yft", b"partial"), ("car_skirt.yft", b"bad")]);
        broken[32..34].fill(255);
        let dlc = nested(&[("car.yft", b"body"), ("car_mods.rpf", &broken), ("car.ytd", b"paint")]);
        let dir = pack(&[("dlc.rpf", &dlc)]);
        let catalog = inspect(&dir.path().join("vehicles.zip")).unwrap();
        assert_eq!(catalog.names(), ["car"]);
        let files = catalog.files("car").unwrap();
        assert_eq!(files["car.ytd"], b"paint");
        assert!(!files.contains_key("car_roof.yft"));
    }

    #[test]
    fn kit_alias_is_scoped_and_skips_alternatives() {
        let cars = nested(&[("car.yft", b"base"), ("other.yft", b"other")]);
        let parts = nested(&[("kit_roof_1.yft", b"fenders"), ("kit_skirt_1.yft", b"bumper"),
            ("kit_b1.yft", b"a"), ("kit_b2.yft", b"b")]);
        let variations = b"<root><Item><modelName>CAR</modelName><kits><Item>123_Kit</Item></kits></Item></root>";
        let cols = b"<root><Item><kitName>123_kit</kitName><visibleMods>
            <Item><modelName>KIT_roof_1</modelName><bone>chassis</bone><type>VMT_ROOF</type></Item>
            <Item><modelName>kit_skirt_1</modelName><bone>chassis</bone><type>VMT_SKIRT</type></Item>
            <Item><modelName>kit_b1</modelName><bone>chassis</bone><type>VMT_BUMPER_F</type></Item>
            <Item><modelName>kit_b2</modelName><bone>chassis</bone><type>VMT_BUMPER_F</type></Item>
        </visibleMods></Item></root>";
        let dlc = nested(&[("kit_mods.rpf", &parts), ("vehicles.rpf", &cars),
            ("carvariations.meta", variations), ("carcols.meta", cols)]);
        let dir = pack(&[("dlc.rpf", &dlc)]);
        let catalog = inspect(&dir.path().join("vehicles.zip")).unwrap();
        assert_eq!(catalog.names(), ["car", "other"]);
        let files = catalog.files("car").unwrap();
        assert_eq!(files["kit_roof_1.yft"], b"fenders");
        assert_eq!(files["kit_skirt_1.yft"], b"bumper");
        assert_eq!(files["kit_b1.yft"], b"a");
        assert_eq!(files["kit_b2.yft"], b"b");
        assert!(!catalog.files("other").unwrap().contains_key("kit_roof_1.yft"));
        assert!(!catalog.files("other").unwrap().contains_key("kit_b1.yft"));
    }

    #[test]
    fn tuning_archives_are_not_vehicle_candidates() {
        let parts = container("custom_hood.yft", [0, 256, 1, 0], b"x");
        let mut encrypted = parts.clone();
        encrypted[12..16].fill(255);
        let dir = pack(&[
            ("replace/NIGHTSHADE_MODS.RPF", &parts),
            ("replace/original/nightshade_mods.rpf", &encrypted),
            ("replace/nightshade.yft", b"body"),
            ("replace/nightshade.ytd", b"paint"),
        ]);
        assert_eq!(
            extract(&dir.path().join("vehicles.zip"), dir.path()).unwrap(),
            "nightshade"
        );
        assert_eq!(
            fs::read(dir.path().join("nightshade/nightshade.ytd")).unwrap(),
            b"paint"
        );
    }

    #[test]
    fn unreadable_entries_do_not_hide_valid_models_or_leak_partial_assets() {
        let mut broken = container("ghost.yft", [0, 256, 1, 0], b"x");
        // A valid first record followed by an invalid name offset.
        broken[4..8].copy_from_slice(&2u32.to_le_bytes());
        broken.copy_within(32..42, 48);
        broken[32..48].fill(0);
        broken[32..34].fill(255);
        let good = container("car.yft", [0, 256, 1, 0], b"c");
        let mut encrypted = good.clone();
        encrypted[12..16].fill(255);
        let dir = pack(&[
            ("broken.rpf", &broken),
            ("dlc.rpf", &good),
            ("protected.rpf", &encrypted),
        ]);
        assert_eq!(
            extract(&dir.path().join("vehicles.zip"), dir.path()).unwrap(),
            "car"
        );
        let dir = pack(&[
            ("empty.ytd", b""),
            ("car.yft", b"c"),
            ("other.rpf", &encrypted),
        ]);
        assert_eq!(
            extract(&dir.path().join("vehicles.zip"), dir.path()).unwrap(),
            "car"
        );
        assert!(!dir.path().join("car/empty.ytd").exists());

        let dir = pack(&[("protected.rpf", &encrypted), ("car.ytd", b"texture")]);
        let error = extract(&dir.path().join("vehicles.zip"), dir.path()).unwrap_err();
        assert!(error.contains("protected.rpf") && error.contains("unencrypted"));
        assert!(!dir.path().join("car").exists());
    }

    #[test]
    fn valid_vehicle_does_not_bypass_rpf_guards() {
        let mut huge = container("car.yft", [0, 256, 1, 0], b"x");
        huge[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        let unsafe_path = container("../car.yft", [0, 256, 1, 0], b"x");
        for bad in [huge, unsafe_path] {
            let dir = pack(&[("good.yft", b"body"), ("bad.rpf", &bad)]);
            assert!(inspect(&dir.path().join("vehicles.zip")).is_err());
        }
    }

    #[test]
    fn optional_engine_errors_do_not_discard_the_dlc() {
        for row in [[0, 256, 4, 1], [0, 256, 8, 0], [4 << 16, 256, 16, 0],
                    [0, 256, MAX_ENGINE_BYTES as u32 + 1, 0]] {
            let bank = container("optional.awc", row, b"ADAT");
            Import::default().rpf(&bank, 0).unwrap();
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
        assert!(matches!(
            Import::default().rpf(&encrypted, 0),
            Err(RpfError::Unreadable(reason)) if reason.contains("unencrypted")
        ));
    }

    #[test]
    fn imports_loose_files_and_folders_directly() {
        let dir = tempfile::tempdir().unwrap();
        let yft = dir.path().join("car.yft");
        let hi = dir.path().join("car_hi.yft");
        let ytd = dir.path().join("car.ytd");
        let meta = dir.path().join("vehicles.meta");
        let extra = dir.path().join("readme.txt");
        fs::write(&yft, b"yft").unwrap();
        fs::write(&hi, b"hi").unwrap();
        fs::write(&ytd, b"ytd").unwrap();
        fs::write(&meta, b"meta").unwrap();
        fs::write(&extra, b"ignore").unwrap();

        let catalog = inspect_paths(&[yft, hi, ytd, meta, extra]).unwrap();
        assert_eq!(catalog.names(), vec!["car"]);
        let lib = tempfile::tempdir().unwrap();
        assert_eq!(catalog.publish(lib.path(), vec!["car".into()]).unwrap(), vec!["car"]);
        assert!(lib.path().join("car/car.yft").exists());
        assert!(lib.path().join("car/car_hi.yft").exists());
        assert!(lib.path().join("car/car.ytd").exists());
        assert!(lib.path().join("car/vehicles.meta").exists());
        assert!(!lib.path().join("car/readme.txt").exists());
    }

    #[test]
    fn rejects_multiple_archives_together() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.zip");
        let b = dir.path().join("b.zip");
        fs::write(&a, b"").unwrap();
        fs::write(&b, b"").unwrap();
        assert!(inspect_paths(&[a, b]).is_err());
    }

    #[test]
    fn excludes_carcols_mod_parts_from_vehicle_list_while_keeping_them_for_import() {
        let carcols = br#"<?xml version="1.0" encoding="UTF-8"?>
<CVehicleModelInfoVarGlobal>
  <Kits>
    <Item>
      <kitName>8831_nisa31_modkit</kitName>
      <visibleMods>
        <Item>
          <modelName>nisa31_spoiler_1</modelName>
          <type>VMT_SPOILER</type>
          <linkedModels>
            <Item>nisa31_spoiler_1_part</Item>
          </linkedModels>
        </Item>
      </visibleMods>
      <linkMods>
        <Item>
          <modelName>nisa31_spoiler_1_part</modelName>
          <bone>chassis</bone>
        </Item>
      </linkMods>
    </Item>
  </Kits>
</CVehicleModelInfoVarGlobal>"#;
        let dir = pack(&[
            ("stream/nisa31.yft", b"body"),
            ("stream/nisa31_hi.yft", b"body_hi"),
            ("stream/tuning/nisa31_spoiler_1.yft", b"spoiler"),
            ("stream/tuning/nisa31_spoiler_1_part.yft", b"linked"),
            ("stream/nisa31_tuning.ytd", b"tex"),
            ("common/carcols.meta", carcols),
        ]);
        let catalog = inspect_paths(&[dir.path().join("vehicles.zip")]).unwrap();
        assert_eq!(catalog.names(), vec!["nisa31"]);
        let lib = tempfile::tempdir().unwrap();
        assert_eq!(
            catalog.publish(lib.path(), vec!["nisa31".into()]).unwrap(),
            vec!["nisa31"]
        );
        assert!(lib.path().join("nisa31/nisa31.yft").exists());
        assert!(lib.path().join("nisa31/nisa31_spoiler_1.yft").exists());
        assert!(lib.path().join("nisa31/nisa31_spoiler_1_part.yft").exists());
        assert!(lib.path().join("nisa31/nisa31_tuning.ytd").exists());
        assert!(lib.path().join("nisa31/carcols.meta").exists());
    }

    #[test]
    fn loose_props_stay_with_their_car() -> Result<()> {
        let meta: &[u8] = b"<root><Item><modelName>CAR</modelName></Item></root>";
        let zip = pack(&[
            ("pack/vehicles.meta", meta),
            ("pack/stream/car.yft", b"car"),
            ("pack/stream/car.ytd", b"textures"),
            ("pack/stream/air_freshener.yft", b"prop"),
            ("pack/stream/other.yft", b"other"),
            ("pack/stream/other.ytd", b"textures"),
        ]);
        let catalog = inspect(&zip.path().join("vehicles.zip"))?;
        // A model with its own textures can still be a vehicle that the metadata leaves out.
        assert_eq!(catalog.names(), ["car", "other"]);
        let library = tempfile::tempdir().map_err(err)?;
        catalog.publish(library.path(), vec!["car".into()])?;
        assert!(library.path().join("car/air_freshener.yft").is_file());
        assert!(!library.path().join("car/other.yft").exists());

        // Without metadata there is nothing to tell them apart.
        let zip = pack(&[("stream/car.yft", b"car"), ("stream/air_freshener.yft", b"prop")]);
        assert_eq!(inspect(&zip.path().join("vehicles.zip"))?.names(), ["air_freshener", "car"]);
        Ok(())
    }
}
