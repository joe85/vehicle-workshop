//! Back to the Future V 2.3.2. Only the user's verified DLC and sound
//! data are imported. All executable code comes from Workshop.
use sha2::{Digest, Sha256};
pub const MODEL: &str = "dmc12_gta5";
pub const PACK: &str = "rvr-dmc.bin";
pub const PARTS: [&str; 12] = [
    "bttf_bulova_clock.yft",
    "bttf_coils_off.yft",
    "bttf_emitter_glowing.yft",
    "bttf_exterior.yft",
    "bttf_interior.yft",
    "bttf_lighting_box.yft",
    "bttf_mrfusion_base.yft",
    "bttf_nohook.yft",
    "bttf_nohookwire.yft",
    "bttf_vents.yft",
    "bttf2_licenseplate.yft",
    "bttf2_underbody.yft",
];
pub const SOUNDS: [&str; 28] = [
    "bttf2/hover/boost.wav",
    "bttf2/hover/hoverUp.wav",
    "bttf2/hover/toHover.wav",
    "bttf2/hover/toRegular.wav",
    "bttf2/timeTravel/lightingStrike.wav",
    "bttf2/timeTravel/mode/cutscene.wav",
    "bttf2/timeTravel/mode/instant.wav",
    "bttf2/timeTravel/reentry.wav",
    "bttf2/timeTravel/sparks.wav",
    "general/doorClose.wav",
    "general/doorOpen.wav",
    "general/engine/idle.wav",
    "general/keypad/0.wav",
    "general/keypad/1.wav",
    "general/keypad/2.wav",
    "general/keypad/3.wav",
    "general/keypad/4.wav",
    "general/keypad/5.wav",
    "general/keypad/6.wav",
    "general/keypad/7.wav",
    "general/keypad/8.wav",
    "general/keypad/9.wav",
    "general/timeCircuits/SID.wav",
    "general/timeCircuits/beep.wav",
    "general/timeCircuits/tfcEnter.wav",
    "general/timeCircuits/tfcError.wav",
    "general/timeCircuits/tfcOff.wav",
    "general/timeCircuits/tfcOn.wav",
];
pub fn checksum(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
pub fn valid_pack(data: &[u8]) -> bool {
    data.len() == 8192786
        && checksum(data) == "902f5ae859cdeaad43f6884d40347f4d7ddabf647ef7afc7657a4f49b79b8678"
}

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};
#[path = "dmc_audio.rs"]
mod dmc_audio;

const CONTROLLERS: [(&str, &str); 5] = [
    ("dmc.luau", include_str!("../tools/delorean/dmc.luau")),
    (
        "dmc_spawn.luau",
        include_str!("../tools/delorean/spawn.luau"),
    ),
    (
        "dmc_flight_audio.luau",
        include_str!("../tools/delorean/flight_audio.luau"),
    ),
    (
        "dmc_cabin.luau",
        include_str!("../tools/delorean/cabin.luau"),
    ),
    ("dmc_fx.luau", include_str!("../tools/delorean/dmc_fx.luau")),
];

fn normal_script(code: &str) -> Vec<u8> {
    code.replace("\r\n", "\n")
        .replace("isolated VISE", "normal VISE")
        .replace("just_pressed(\"H\")", "just_pressed(\"B\")")
        .replace("just_pressed(\"J\")", "just_pressed(\"O\")")
        .replace("just_pressed(\"I\")", "just_pressed(\"M\")")
        .replace(
            "message(\"DMC-12 online\")",
            "message(\"B Flight    O Doors    M Cabin    T Arm    Y Date\")",
        )
        .replace('\n', "\r\n")
        .into_bytes()
}
fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

fn plain(file: &Path) -> io::Result<()> {
    let m = fs::symlink_metadata(file)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(invalid("Linked DeLorean files are unsupported"));
        }
    }
    if m.is_symlink() {
        return Err(invalid("Linked DeLorean files are unsupported"));
    }
    Ok(())
}

pub fn read_pack(path: &Path) -> io::Result<Vec<u8>> {
    plain(path)?;
    if fs::metadata(path)?.len() != 8192786 {
        return Err(invalid("Incomplete DMC-12 audio pack"));
    }
    let bytes = fs::read(path)?;
    if !valid_pack(&bytes) {
        return Err(invalid("Changed DMC-12 audio pack. Reimport BTTFV 2.3.2."));
    }
    Ok(bytes)
}

fn runtime(pack: &[u8], plugin: Vec<u8>) -> BTreeMap<String, Vec<u8>> {
    // Only called after checking the entire fixed-size sound pack.
    let mut result = BTreeMap::new();
    let mut offset = 0;
    let mut sounds = BTreeMap::new();
    for path in SOUNDS {
        let len = u32::from_le_bytes(pack[offset..offset + 4].try_into().unwrap()) as usize;
        offset += 4;
        let name = path.rsplit('/').next().unwrap();
        sounds.insert(name, &pack[offset..offset + len]);
        offset += len;
    }
    let [lift, thrust] = dmc_audio::layers(
        sounds["hoverUp.wav"],
        sounds["idle.wav"],
        sounds["boost.wav"],
    );
    sounds.remove("idle.wav");
    for (name, data) in sounds {
        result.insert(format!("scripts/dmc/{name}"), data.to_vec());
    }
    result.insert("scripts/dmc/lift.wav".into(), lift);
    result.insert("scripts/dmc/thrust.wav".into(), thrust);
    for (name, code) in CONTROLLERS {
        result.insert(format!("scripts/{name}"), normal_script(code));
    }
    result.insert("plugins/dmc-fold.asi".into(), plugin);
    result
}

// Never trust a path from an installed manifest or import as a destination.
fn known(name: &str) -> bool {
    matches!(
        name,
        "plugins/dmc-fold.asi" | "scripts/dmc/lift.wav" | "scripts/dmc/thrust.wav"
    ) || CONTROLLERS
        .iter()
        .any(|(file, _)| name == format!("scripts/{file}"))
        || SOUNDS
            .iter()
            .any(|s| name == format!("scripts/dmc/{}", s.rsplit('/').next().unwrap()))
}

/// Plan the same-volume renames with the rest of the package. Never
/// execute or install code from the OIV or a prepared collection.
pub fn stage(
    mods: &Path,
    stage: &Path,
    vehicle: Option<&Path>,
    moves: &mut Vec<(PathBuf, PathBuf)>,
) -> io::Result<()> {
    let runner = mods
        .parent()
        .ok_or_else(|| invalid("Missing VISE folder"))?;
    let store = mods.join(".workshop");
    let index = store.join("dmc12-files.json");
    let pack = vehicle.map(|dir| dir.join(PACK));
    let installing = match &pack {
        Some(p) => p.try_exists()?,
        None => false,
    };
    if !installing && !index.try_exists()? {
        return Ok(());
    }
    plain(runner)?;
    for dir in [
        &store,
        &runner.join("plugins"),
        &runner.join("scripts"),
        &runner.join("scripts/dmc"),
    ] {
        if !dir.try_exists()? {
            fs::create_dir(dir)?
        }
        plain(dir)?;
    }
    let previous: BTreeMap<String, String> = if index.try_exists()? {
        plain(&index)?;
        let records = serde_json::from_slice(&fs::read(&index)?)?;
        moves.push((index.clone(), stage.join("previous-dmc.json")));
        records
    } else {
        BTreeMap::new()
    };
    let mut next = BTreeMap::new();
    if installing {
        if !runner.join("plugins/vise-luau.asi").is_file() {
            return Err(invalid("The time machine needs VISE with the Luau plugin."));
        }
        let exe = std::env::current_exe()?;
        let asi = exe.parent().unwrap().join("rageconv/dmc-fold.asi");
        plain(asi.parent().unwrap())?;
        plain(&asi)?;
        let plugin = fs::read(asi).map_err(|_| {
            invalid("Missing rageconv/dmc-fold.asi. Extract the full Workshop ZIP.")
        })?;
        if !plugin.starts_with(b"MZ") {
            return Err(invalid("Invalid bundled wheel plugin"));
        }
        next = runtime(&read_pack(&pack.unwrap())?, plugin);
    }
    let mut owned = BTreeMap::new();
    for (i, (name, hash)) in previous.iter().enumerate() {
        if !known(name) {
            return Err(invalid("Unexpected file in DeLorean manifest"));
        }
        let dest = runner.join(name);
        if !dest.try_exists()? {
            continue;
        }
        plain(&dest)?;
        if checksum(&fs::read(&dest)?) != *hash {
            if installing {
                return Err(invalid(format!(
                    "Preserved modified file {name}. Back it up before reinstalling."
                )));
            }
            continue;
        }
        if next.get(name).is_some_and(|bytes| checksum(bytes) == *hash) {
            owned.insert(name.clone(), hash.clone());
            next.remove(name);
        } else {
            moves.push((dest, stage.join(format!("old-dmc-{i}"))));
        }
    }
    for (i, (name, bytes)) in next.into_iter().enumerate() {
        let dest = runner.join(&name);
        if !previous.contains_key(&name) && dest.try_exists()? {
            plain(&dest)?;
            let current = fs::read(&dest)?;
            // Keep the manual build unowned. Its two Python-rendered loops
            // differ from the native render by a few PCM rounding bits.
            let legacy = match name.as_str() {
                "plugins/dmc-fold.asi" => {
                    "efa72c469345a01fd829d6746f61f6aca23cd0f3caba2a989f5bde05b91d821f"
                }
                "scripts/dmc/lift.wav" => {
                    "98d1ae1ff565993835bfc529db6987a97c3469d87a040e4fc0b1a6810bf2eb2b"
                }
                "scripts/dmc/thrust.wav" => {
                    "9ff99d3eb692135f5313562ce159e7e5739ed830d98e4d427986e21852ebc9c3"
                }
                _ => "",
            };
            if current == bytes || (!legacy.is_empty() && checksum(&current) == legacy) {
                continue;
            }
            return Err(invalid(format!("Another file already exists at {name}. Back it up before installing the time machine.")));
        }
        let tmp = stage.join(format!("new-dmc-{i}"));
        fs::write(&tmp, &bytes)?;
        owned.insert(name, checksum(&bytes));
        moves.push((tmp, dest));
    }
    if !owned.is_empty() {
        let tmp = stage.join("next-dmc.json");
        fs::write(&tmp, serde_json::to_vec(&owned)?)?;
        moves.push((tmp, index));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_car_does_not_install_a_runtime() {
        let tmp = tempfile::tempdir().unwrap();
        let mut moves = vec![];
        stage(
            &tmp.path().join("mods"),
            tmp.path(),
            Some(tmp.path()),
            &mut moves,
        )
        .unwrap();
        assert!(moves.is_empty());
        assert!(!tmp.path().join("scripts").exists());
        assert!(!valid_pack(&vec![0; 8192786]));
    }

    #[test]
    fn removal_preserves_modified_files_and_rejects_unknown_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mods = root.join("mods");
        let index = mods.join(".workshop/dmc12-files.json");
        fs::create_dir_all(index.parent().unwrap()).unwrap();
        fs::create_dir(root.join("scripts")).unwrap();
        let mut files = BTreeMap::new();
        for name in ["scripts/dmc.luau", "scripts/dmc_fx.luau"] {
            fs::write(root.join(name), b"original").unwrap();
            files.insert(name, checksum(b"original"));
        }
        fs::write(root.join("scripts/dmc.luau"), b"edited").unwrap();
        fs::write(&index, serde_json::to_vec(&files).unwrap()).unwrap();
        let mut moves = vec![];
        stage(&mods, root, None, &mut moves).unwrap();
        assert_eq!(moves.len(), 2);
        assert_eq!(moves[1].0, root.join("scripts/dmc_fx.luau"));
        files.insert("scripts/../vise.ini", checksum(b"other"));
        fs::write(&index, serde_json::to_vec(&files).unwrap()).unwrap();
        assert!(stage(&mods, root, None, &mut vec![]).is_err());
    }
}
