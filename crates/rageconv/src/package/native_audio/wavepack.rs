//! Experimental single-bank wavepack for 1.0.2.1. The local single-entry
//! directory fixes the inner filename. Each vehicle gets a private pack
//! stem, hence a distinct pack/member lookup even with that fixed name.
use super::*;
use std::io::{Read, Seek, SeekFrom};

pub(super) const TRANSPORT: &str = "story-wavepack-v1";
pub(super) const CHANGESET: &str = "ccs_story000_audio_rpf.meta";
pub(super) const MEMBER: &str = "meditation";
pub(super) const CAPACITY: usize = 5_388_432;

pub(super) fn valid_key(key: &str) -> bool {
    key.strip_prefix("vw_engine_")
        .is_some_and(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub(super) fn make(audio: &Path, key: &str, bank: &[u8]) -> Result<Vec<u8>> {
    // Reuse only the directory and trailer of the single uncompressed,
    // unencrypted AWC slot. Never read its original sample payload.
    const START: u64 = 8_183_656_448;
    const PREFIX: usize = 4096;
    const TAIL: usize = 48;
    if !valid_key(key) || bank.is_empty() || bank.len() > CAPACITY {
        return Err("Invalid or oversized private wavepack".into());
    }
    let mut src = fs::File::open(audio)?;
    let mut layout = [0; PREFIX + TAIL];
    src.seek(SeekFrom::Start(START))?;
    src.read_exact(&mut layout[..PREFIX])?;
    src.seek(SeekFrom::Current(CAPACITY as i64))?;
    src.read_exact(&mut layout[PREFIX..])?;
    if digest(&layout) != "157d543e77555b7073a31e4d28853ba99f477f477e051d89351431ed75411299" {
        return Err("Unsupported wavepack layout".into());
    }
    let id = Sha256::digest(format!("audio:/sfx/{key}.rpf").as_bytes());
    if id[..8] == layout[16..24] || id[..8] == [0; 8] {
        return Err("Invalid private archive ID".into());
    }
    layout[16..24].copy_from_slice(&id[..8]);
    let mut data = Vec::with_capacity(PREFIX + CAPACITY + TAIL);
    data.extend(&layout[..PREFIX]);
    data.extend(bank);
    data.resize(PREFIX + CAPACITY, 0);
    data.extend(&layout[PREFIX..]);
    Ok(data)
}

pub(super) fn registration(audio: &Path, keys: &[String]) -> Result<Vec<u8>> {
    let path = audio
        .parent()
        .ok_or("Missing game folder")?
        .join("pack/story000/story000.rpf");
    let mut file = fs::File::open(path)?;
    file.seek(SeekFrom::Start(16_694_259_712))?;
    let mut xml = Vec::new();
    flate2::read::ZlibDecoder::new(file.take(496))
        .take(3514)
        .read_to_end(&mut xml)?;
    if digest(&xml) != "df5ce94829ac29c27899438929056e0c1b6150a467bed6012dc11aba49d1bb2f" {
        return Err("Unsupported story audio changeset".into());
    }
    let mut text = String::from_utf8(xml)?;
    let end = text.find("</fileList>").ok_or("Missing wavepack list")?;
    let mut items = String::new();
    for key in keys {
        if !valid_key(key) {
            return Err("Invalid wavepack key".into());
        }
        items.push_str(&format!("<Item><filename>audio:/sfx/{key}.rpf</filename><fileType>AUDIO_RPF_FILE</fileType><flags>Persistent</flags><contents>CONTENTS_AUDIO_WAVEDATA</contents></Item>\r\n  "));
    }
    text.insert_str(end, &items);
    Ok(text.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires 1.0.2.1 audio and story archives"]
    fn private_ids_and_registration() -> Result<()> {
        let audio = PathBuf::from(std::env::var("RAGECONV_AUDIO_ARCHIVE")?);
        let keys = [
            "vw_engine_0000000000000001".to_string(),
            "vw_engine_0000000000000002".to_string(),
        ];
        let a = make(&audio, &keys[0], b"test")?;
        let b = make(&audio, &keys[1], b"test")?;
        assert_ne!(q(&a, 16), q(&b, 16));
        assert_eq!(&a[4096..4100], b"test");
        assert!(a[4100..4096 + CAPACITY].iter().all(|x| *x == 0));
        assert!(make(&audio, &keys[0], &a).is_err());
        let xml = String::from_utf8(registration(&audio, &keys)?)?;
        let doc = roxmltree::Document::parse(&xml)?;
        for key in keys {
            let path = format!("audio:/sfx/{key}.rpf");
            assert_eq!(
                doc.descendants()
                    .filter(|node| node.has_tag_name("Item")
                        && super::super::super::text(*node, "filename") == path)
                    .count(),
                1
            );
        }
        Ok(())
    }
}
