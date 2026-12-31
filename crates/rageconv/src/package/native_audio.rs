//! Native GTA VI engine audio for the 1.0.2.1 build.
//! No scripts or external playback. Keep the source in the package so
//! rebuilding the fleet can reproduce all private records transactionally.
use super::*;
mod pcm;
mod rel;
mod wavepack;
mod xma;
const ADDON: &str = "vise-addon-v1";
fn bank_id(pack: &str) -> u32 {
    j(&format!("{pack}/{}", wavepack::MEMBER))
}

const SOURCE: &str = "rvr-engine-source.bin";
const LIMIT: u64 = 32 * 1024 * 1024;
pub fn enabled() -> bool {
    std::env::var_os("RAGECONV_AUDIO_ARCHIVE").is_some()
}
fn source(path: &Path) -> Result<Vec<u8>> {
    install::plain(path)?;
    let m = fs::metadata(path)?;
    if !m.is_file() || m.len() > LIMIT {
        return Err("Invalid engine source size".into());
    }
    Ok(fs::read(path)?)
}
fn recording(src: &Path) -> Result<Option<(String, PathBuf)>> {
    if src.join("vehicles.meta").try_exists()? {
        install::plain(&src.join("vehicles.meta"))?;
    }
    let Some(model) = src.file_name().and_then(|n| n.to_str()) else {
        return Ok(None);
    };
    let key = rageconv::preview_style::model_entry(src, "vehicles.meta", model)
        .map(|row| {
            row.findtext("audioNameHash", "")
                .trim()
                .to_ascii_lowercase()
        })
        .unwrap_or_default();
    let key = if key.is_empty() || key == "null" {
        model
    } else {
        &key
    };
    if key.len() > 120
        || !key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    {
        return Ok(None);
    }
    let path = src.join(format!("{key}.awc"));
    if !path.try_exists()? {
        return Ok(None);
    }
    Ok(Some((key.to_owned(), path)))
}

pub(super) fn preview(src: &Path, selected: Option<&str>) -> Result<()> {
    use std::io::Write;
    install::plain(src)?;
    let Some((key, path)) = recording(src)? else {
        if selected.is_some() {
            return Err("Missing engine recording".into());
        }
        println!("null");
        return Ok(());
    };
    let bytes = source(&path)?;
    let tracks = pcm::read(&bytes);
    let mut clips = vec![];
    for name in pcm::TRACKS {
        let Some((rate, samples)) = tracks
            .as_ref()
            .and_then(|t| t.get(name))
            .and_then(pcm::samples)
        else {
            continue;
        };
        if selected == Some(name) {
            let mut out = std::io::stdout().lock();
            let len = samples.len() as u32;
            out.write_all(b"RIFF")?;
            out.write_all(&(36 + len).to_le_bytes())?;
            out.write_all(b"WAVEfmt ")?;
            out.write_all(&pack([
                16,
                0x00010001,
                rate as u32,
                2 * rate as u32,
                0x00100002,
            ]))?;
            out.write_all(b"data")?;
            out.write_all(&len.to_le_bytes())?;
            out.write_all(samples)?;
            return Ok(());
        }
        let frames = samples.len() / 2;
        let peaks: Vec<_> = (0..80)
            .map(|i| {
                samples[(i * frames / 80) * 2..((i + 1) * frames / 80) * 2]
                    .chunks_exact(2)
                    .map(|x| i16::from_le_bytes([x[0], x[1]]).unsigned_abs())
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        clips.push(json!({"id":name,"rate":rate,"frames":frames,"peaks":peaks}));
    }
    if selected.is_some() {
        return Err("Unknown or unsupported engine clip".into());
    }
    println!("{}", json!({"bank":key,"clips":clips}));
    Ok(())
}

/// Whether the game can use the six engine and exhaust tracks of a recording.
fn usable(data: &[u8]) -> bool {
    pcm::bank(data, wavepack::MEMBER).is_some_and(|b| b.len() <= wavepack::CAPACITY)
}

/// Whether a package brings its own engine sound. The others keep the donor's.
pub(super) fn custom(folder: &Path) -> Result<bool> {
    let path = folder.join(SOURCE);
    if !path.try_exists()? {
        return Ok(false);
    }
    if !usable(&source(&path)?) {
        return Err("Invalid engine source".into());
    }
    Ok(true)
}

pub fn prepare(src: &Path, folder: &Path) -> Result<()> {
    let Some((key, path)) = recording(src)? else {
        return Ok(());
    };
    if !enabled() {
        println!(
            "workshop:Missing engine registration or game archive, retaining donor audio for {key}"
        );
        return Ok(());
    }
    let data = source(&path)?;
    if !usable(&data) {
        println!("workshop:Unsupported engine bank {key}, retaining native defaults");
        return Ok(());
    }
    fs::write(folder.join(SOURCE), data)?;
    println!("workshop:Prepared six native engine channels from {key}");
    Ok(())
}

// The registered stream has a single AWC slot. All private vehicle routes
// share it, with separate track IDs for each distinct source recording.
fn registration(vi: &Path) -> Result<(String, Vec<u8>)> {
    let path = vi.join("engine-bank.dat");
    let bytes = source(&path)?;
    if digest(&bytes) != "625600c33dceb22cd2bb64b72b442207c29c9cf9ee7a3c28cb7d5267821d809b" {
        return Err("Invalid 1.0.2.1 engine bank registration".into());
    }
    let split = bytes
        .iter()
        .position(|&b| b == b'\n')
        .ok_or("Missing engine bank name")?;
    let key = std::str::from_utf8(&bytes[..split])?;
    if !wavepack::valid_key(key) {
        return Err("Invalid engine bank name".into());
    }
    Ok((key.to_owned(), bytes[split + 1..].to_vec()))
}

pub fn generate(
    vi: &Path,
    stage: &Path,
    doc: &mut Doc,
    models: &BTreeMap<String, String>,
    dirs: &BTreeMap<String, PathBuf>,
    report: &mut Value,
) -> Result<()> {
    let mut owners = Vec::new();
    let mut defaults = Vec::new();
    for (name, donor) in models {
        let src = dirs[name].join(SOURCE);
        if src.try_exists()? {
            owners.push((name, donor, src));
        } else if enabled()
            && report["records"][name]["window_tracks"].is_array()
            && doc.model(name).is_some_and(|(_, row)| u(row, 252) == 0)
        {
            defaults.push((name, donor));
        }
    }
    if owners.is_empty() && defaults.is_empty() {
        return Ok(());
    }
    let audio = PathBuf::from(std::env::var_os("RAGECONV_AUDIO_ARCHIVE").ok_or(
        "An installed custom engine requires the game audio archive and bank registration",
    )?);
    let mut tables = rel::Tables::load(&audio)?;
    let mut registered = 0;
    for (model, donor) in defaults {
        if tables.inherit(model, donor)? {
            registered += 1;
            report["records"][model]["window_audio"] = json!(donor);
        }
    }
    // Window motors need no new samples, wave pack or engine bank.
    if owners.is_empty() {
        if registered > 0 {
            let data = tables.finish_vehicles()?;
            report["native_engine_files"] = json!({(rel::GAME):digest(&data)});
            fs::write(stage.join(rel::GAME), data)?;
        }
        return Ok(());
    }
    let (pack, names) = registration(vi)?;
    let mut tracks = BTreeMap::new();
    let mut prefixes = HashMap::new();
    let mut routes = Vec::new();
    for (name, donor, src) in owners {
        let bytes = source(&src)?;
        let key = format!("vw_engine_{:016x}", h(name));
        let hash = digest(&bytes);
        let prefix = if tracks.is_empty() {
            String::new()
        } else {
            format!("{key}_")
        };
        if !prefixes.contains_key(&hash) {
            let extra = pcm::encode(&bytes, wavepack::MEMBER, &prefix)
                .ok_or_else(|| format!("Invalid engine source for {name}"))?;
            if extra.keys().any(|k| tracks.contains_key(k)) {
                return Err("Duplicate engine track ID".into());
            }
            tracks.extend(extra);
            if tracks.values().map(|(_, t)| t[&0x55].len()).sum::<usize>() > wavepack::CAPACITY {
                return Err("Custom engines exceed the shared audio bank capacity. Uninstall another custom engine vehicle first.".into());
            }
            prefixes.insert(hash.clone(), prefix);
        }
        routes.push((name, donor, key, prefixes[&hash].clone()));
    }
    let bank = pcm::serialize(&tracks).ok_or("Cannot assemble engine bank")?;
    if bank.len() > wavepack::CAPACITY {
        return Err(
            "Custom engines exceed the shared audio bank capacity including metadata".into(),
        );
    }
    let archive = wavepack::make(&audio, &pack, &bank)?;
    tables.register(&pack, names, bank.len() as u32)?;
    for (name, donor, key, prefix) in routes {
        tables.add(name, &key, donor, &prefix)?;
        let (index, row) = doc.model(name).ok_or("Missing engine owner")?;
        let id = q(row, 8);
        let row = doc.blocks[index]
            .1
            .chunks_exact_mut(1152)
            .find(|r| q(r, 8) == id)
            .ok_or("Missing vehicle row")?;
        // Select model-keyed audio without changing the donor or other cars.
        put(row, 252, 0);
        report["records"][name]["native_engine"] = json!({"name":name,"hash":j(name),"model_hash64":format!("{:016x}",h(name)),
            "bank_hash":bank_id(&pack),"pack":pack,"member":wavepack::MEMBER,"track_prefix":prefix,"archive_id":format!("{:016x}",q(&archive,16))});
    }
    let mut files = BTreeMap::new();
    let file = format!("{pack}.rpf");
    files.insert(file.clone(), digest(&archive));
    fs::write(stage.join(file), archive)?;
    for (file, data) in tables.finish()? {
        files.insert(file.to_string(), digest(&data));
        fs::write(stage.join(file), data)?;
    }
    let xml = wavepack::registration(&audio, &[pack])?;
    files.insert(wavepack::CHANGESET.to_string(), digest(&xml));
    fs::write(stage.join(wavepack::CHANGESET), xml)?;
    println!(
        "workshop:Registered {} custom engine track(s)",
        tracks.len()
    );
    report["native_engine_transport"] = json!(wavepack::TRANSPORT);
    report["native_engine_files"] = json!(files);
    Ok(())
}

pub fn stage(
    mods: &Path,
    stage: &Path,
    before: &Value,
    moves: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<()> {
    let after = if stage.join(REPORT).is_file() {
        read_json(&stage.join(REPORT))?
    } else {
        Value::Null
    };
    let list = |v: &Value| -> Result<BTreeMap<String, String>> {
        Ok(v.get("native_engine_files")
            .map(|f| serde_json::from_value(f.clone()))
            .transpose()?
            .unwrap_or_default())
    };
    let old = list(before)?;
    let new = list(&after)?;
    if old.is_empty() && new.is_empty() {
        return Ok(());
    }
    let audio = mods.join("audio");
    for folder in [&audio, &audio.join("config"), &audio.join("sfx")] {
        install::dir(folder)?;
    }
    // Old manifests tracked loose files under audio/sfx. Migrate them in
    // the same transaction and never take over a different mod's addon.
    let bank_dir = |report: &Value| -> Result<PathBuf> {
        match report.get("native_engine_transport") {
            None => Ok(audio.join("sfx")),
            Some(value) if value.as_str() == Some(wavepack::TRANSPORT) => {
                let story = mods.join("story000");
                install::dir(&story)?;
                install::dir(&story.join("changesets"))?;
                Ok(audio.join("sfx"))
            }
            Some(value) if value.as_str() == Some(ADDON) => {
                let stream = mods.join("stream");
                install::plain(&stream)?;
                let banks = stream.join("engine_banks");
                install::dir(&banks)?;
                let addon = banks.join("addon");
                install::dir(&addon)?;
                Ok(addon)
            }
            _ => Err("Unknown native engine transport".into()),
        }
    };
    let prior_dir = bank_dir(before)?;
    let next_dir = bank_dir(&after)?;
    let target = |name: &str, dir: &Path, report: &Value| -> Result<PathBuf> {
        if [rel::CONFIG, rel::GAME, rel::SOUNDS].contains(&name) {
            return Ok(audio.join("config").join(name));
        }
        let rpf = report["native_engine_transport"].as_str() == Some(wavepack::TRANSPORT);
        if rpf && name == wavepack::CHANGESET {
            return Ok(mods.join("story000/changesets").join(name));
        }
        let valid = name
            .strip_suffix(if rpf { ".rpf" } else { ".awc" })
            .is_some_and(wavepack::valid_key);
        if !valid {
            return Err("Invalid native engine path".into());
        }
        Ok(dir.join(name))
    };
    for (name, hash) in &old {
        let file = target(name, &prior_dir, before)?;
        install::plain(&file)?;
        if fs::metadata(&file)?.len() > LIMIT || digest(&fs::read(&file)?) != *hash {
            return Err(format!("Modified audio file {name}").into());
        }
        moves.push((file, stage.join(format!("old-{name}"))));
    }
    for name in new.keys() {
        let file = target(name, &next_dir, &after)?;
        let owned = old.contains_key(name) && target(name, &prior_dir, before)? == file;
        if !owned && file.try_exists()? {
            return Err(format!("Another mod owns {name}").into());
        }
        moves.push((stage.join(name), file));
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Adds an engine recording to a package: silence in all six tracks.
    pub(in crate::package) fn add_recording(folder: &Path) -> Result<()> {
        Ok(fs::write(folder.join(SOURCE), silence())?)
    }

    fn silence() -> Vec<u8> {
        const FRAMES: u32 = 8192;
        let mut format = vec![0; 24];
        put(&mut format, 0, FRAMES);
        format[8..10].copy_from_slice(&32000u16.to_le_bytes());
        let grains = pack([0, 20f32.to_bits(), 0, FRAMES / 2, 20f32.to_bits(), 0, 0.5f32.to_bits()]);
        let tags = [(0xfau64, format), (0x55, vec![0; 2 * FRAMES as usize]), (0x5a, grains), (0xd9, vec![0; 4])];
        let count = pcm::TRACKS.len();
        let limit = 16 + 6 * count + 8 * tags.len() * count;
        let mut bank = b"ADAT\x01\0\x01\xff".to_vec();
        bank.extend(pack([count as u32, limit as u32]));
        for i in 0..count {
            bank.extend(((i * tags.len()) as u16).to_le_bytes());
        }
        for name in pcm::TRACKS {
            bank.extend((j(name) & 0x1fff_ffff | (tags.len() as u32) << 29).to_le_bytes());
        }
        let first = bank.len();
        bank.resize(limit, 0);
        for i in 0..count {
            for (k, (tag, data)) in tags.iter().enumerate() {
                let value = tag << 56 | (data.len() as u64) << 28 | bank.len() as u64;
                set(&mut bank, first + 8 * (i * tags.len() + k), value);
                bank.extend(data);
            }
        }
        bank
    }

    #[test]
    fn only_a_usable_recording_is_a_custom_engine() -> Result<()> {
        let root = tempfile::tempdir()?;
        assert!(!custom(root.path())?);
        add_recording(root.path())?;
        assert!(custom(root.path())?);
        // Without all six tracks, the car keeps the donor's sound.
        let mut bank = silence();
        put(&mut bank, 28, 0);
        assert!(!usable(&bank));
        fs::write(root.path().join(SOURCE), bank)?;
        assert!(custom(root.path()).is_err());
        Ok(())
    }

    #[test]
    fn refuses_unowned_or_edited_files_and_unsafe_paths() -> Result<()> {
        let mods = tempfile::tempdir()?;
        let temp = tempfile::tempdir()?;
        let file = mods.path().join("audio/config").join(rel::GAME);
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(&file, b"external")?;
        let manifest = |key: &str| json!({"native_engine_files":{(key):digest(b"original")}});
        fs::write(
            temp.path().join(REPORT),
            serde_json::to_vec(&manifest(rel::GAME))?,
        )?;
        let mut moves = vec![];
        for old in [Value::Null, manifest(rel::GAME), manifest("../other.awc")] {
            assert!(stage(mods.path(), temp.path(), &old, &mut moves).is_err());
            assert!(moves.is_empty());
            assert_eq!(fs::read(&file)?, b"external");
        }
        Ok(())
    }

    #[test]
    fn stock_bank_keys_include_the_pack() {
        for (name, expected) in [
            ("drafter", 0x580bc989),
            ("xls", 0x084c98d6),
            ("cliffhanger", 0xd9989e30),
            ("pulsebike", 0x90c800ad),
            ("schutzen", 0x37c4c74b),
            ("transmission", 0x9b598078),
        ] {
            assert_eq!(j(&format!("core.vehicles.engines/{name}")), expected);
        }
    }

    #[test]
    fn migrate_loose_bank_without_overwriting_an_addon() -> Result<()> {
        let mods = tempfile::tempdir()?;
        let staged = tempfile::tempdir()?;
        let name = "vw_engine_0000000000000001.awc";
        let legacy = mods.path().join("audio/sfx").join(name);
        let next = mods.path().join("stream/engine_banks/addon").join(name);
        fs::create_dir_all(legacy.parent().unwrap())?;
        fs::create_dir_all(next.parent().unwrap())?;
        fs::write(&legacy, b"old")?;
        fs::write(&next, b"unrelated")?;
        let before = json!({"native_engine_files":{(name):digest(b"old")}});
        let after =
            json!({"native_engine_files":{(name):digest(b"new")}, "native_engine_transport":ADDON});
        fs::write(staged.path().join(REPORT), serde_json::to_vec(&after)?)?;
        fs::write(staged.path().join(name), b"new")?;
        assert!(stage(mods.path(), staged.path(), &before, &mut vec![]).is_err());
        assert_eq!(fs::read(&next)?, b"unrelated");
        fs::remove_file(&next)?;
        let mut moves = vec![];
        stage(mods.path(), staged.path(), &before, &mut moves)?;
        assert_eq!(
            moves,
            vec![
                (legacy, staged.path().join(format!("old-{name}"))),
                (staged.path().join(name), next)
            ]
        );
        Ok(())
    }

    #[test]
    fn story_pack_migration_ownership_and_removal() -> Result<()> {
        let mods = tempfile::tempdir()?;
        let staged = tempfile::tempdir()?;
        let addon = "vw_engine_0000000000000001.awc";
        let pack = "vw_engine_0000000000000001.rpf";
        let old = mods.path().join("stream/engine_banks/addon").join(addon);
        fs::create_dir_all(old.parent().unwrap())?;
        fs::write(&old, b"old")?;
        let before =
            json!({"native_engine_transport":ADDON,"native_engine_files":{(addon):digest(b"old")}});
        let after = json!({"native_engine_transport":wavepack::TRANSPORT,"native_engine_files":{(pack):digest(b"new"),(wavepack::CHANGESET):digest(b"xml")}});
        fs::write(staged.path().join(REPORT), serde_json::to_vec(&after)?)?;
        let mut moves = vec![];
        stage(mods.path(), staged.path(), &before, &mut moves)?;
        assert_eq!(moves.len(), 3);
        let xml = mods
            .path()
            .join("story000/changesets")
            .join(wavepack::CHANGESET);
        fs::write(&xml, b"other mod")?;
        assert!(stage(mods.path(), staged.path(), &before, &mut vec![]).is_err());
        fs::remove_file(staged.path().join(REPORT))?;
        fs::write(mods.path().join("audio/sfx").join(pack), b"new")?;
        assert!(stage(mods.path(), staged.path(), &after, &mut vec![]).is_err());
        fs::write(&xml, b"xml")?;
        let mut removal = vec![];
        stage(mods.path(), staged.path(), &after, &mut removal)?;
        assert_eq!(removal.len(), 2);
        Ok(())
    }

    #[test]
    fn no_bank_keeps_donor_and_model_name_is_the_default() -> Result<()> {
        let root = tempfile::tempdir()?;
        let car = root.path().join("example");
        fs::create_dir(&car)?;
        assert!(recording(&car)?.is_none());
        prepare(&car, &car)?;
        assert!(!car.join(SOURCE).exists());
        fs::write(car.join("example.awc"), b"ADAT")?;
        assert_eq!(recording(&car)?.unwrap().0, "example");
        fs::write(car.join("vehicles.meta"), b"<root><Item><modelName>example</modelName><audioNameHash>OTHER</audioNameHash></Item></root>")?;
        assert!(recording(&car)?.is_none());
        Ok(())
    }

    #[test]
    fn truncated_or_invalid_tables_are_rejected() {
        let mut bank = b"ADAT\x01\0\x01\xff".to_vec();
        bank.extend(pack([6, 52]));
        bank.resize(52, 0);
        for i in 0..=bank.len() {
            assert!(pcm::bank(&bank[..i], "test").is_none());
        }
        put(&mut bank, 12, u32::MAX);
        assert!(pcm::bank(&bank, "test").is_none());
    }

    #[test]
    #[ignore = "requires WORKSHOP_ENGINE_FIXTURE pointing to a six-track PCM engine AWC"]
    fn six_channel_fixture() -> Result<()> {
        let bytes = source(Path::new(&std::env::var("WORKSHOP_ENGINE_FIXTURE")?))?;
        let mut first = pcm::encode(&bytes, "test", "").unwrap();
        let out = pcm::serialize(&first).unwrap();
        first.extend(pcm::encode(&bytes, "test", "other_").unwrap());
        let combined = pcm::serialize(&first).unwrap();
        assert_eq!(u(&combined, 8), 12);
        for name in pcm::TRACKS {
            for prefix in ["", "other_"] {
                let id = j(&format!("{prefix}{name}")) & 0x1fff_ffff;
                assert!((0..12).any(|i| u(&combined, 92 + 4 * i) & 0x1fff_ffff == id));
            }
        }
        assert_eq!(&out[..8], b"ADAT\x01\0\x21\xff");
        assert_eq!(u(&out, 8), 6);
        assert_eq!(out.len() % 2048, 0);
        for i in 0..6 {
            let first = 80 + 8 * u16at(&out, 16 + 2 * i);
            let count = (u(&out, 56 + 4 * i) >> 29) as usize;
            let mut tags = BTreeMap::new();
            for desc in out[first..first + count * 8].chunks_exact(8) {
                let at = (q(desc, 0) & 0xfffffff) as usize;
                let len = ((q(desc, 0) >> 28) & 0xfffffff) as usize;
                if desc[7] == 0x55 {
                    assert_eq!(at % xma::PACKET, 0);
                }
                tags.insert(desc[7], &out[at..at + len]);
            }
            let info = tags[&0x76];
            assert_eq!(&info[28..30], &[5, 1]);
            assert_eq!(u16at(info, 18), u(info, 12).div_ceil(128) as usize);
            let seek = tags[&0xa3];
            let data = tags[&0x55];
            assert_eq!(data.len(), seek.len() / 4 * xma::PACKET);
            let mut total = 0;
            for (i, packet) in data.chunks_exact(xma::PACKET).enumerate() {
                assert_eq!(u(seek, 4 * i), total);
                assert!(packet[0] >> 2 > 0);
                total += u32::from(packet[0] >> 2) * 512;
            }
            assert_eq!(total, u(info, 0));
            assert!((384..896).contains(&(total - u(info, 12))));
        }
        assert!(pcm::bank(&bytes[..u(&bytes, 12) as usize], "test").is_none());
        Ok(())
    }
}
