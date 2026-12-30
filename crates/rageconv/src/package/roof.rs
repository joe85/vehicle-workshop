//! Convert a mod's own retractable roof to a per-model native clip dictionary.
use super::*;
use rageconv::ir::Bone;
use super::clip::{encode, Key};

#[path = "../../../../shared/roof.rs"]
mod names;
mod ycd;
pub(super) mod popup;

pub(super) struct Source {
    file: PathBuf,
    clip: String,
    bones: Vec<Bone>,
}

pub(super) struct Converted {
    pub bytes: Vec<u8>,
    pub channels: Vec<(usize, u8)>,
}

// A clip can translate a joint whose GTA V flags only permit rotation.
// VI silently ignores the disabled channels even as the roof state advances.
pub(super) fn enable_channels(
    body: &mut [u8],
    table: usize,
    channels: &[(usize, u8)],
) -> Result<()> {
    for &(index, mask) in channels {
        let flags = body
            .get_mut(table + index * 80 + 64)
            .ok_or("Missing roof joint flags")?;
        *flags |= mask;
    }
    Ok(())
}

impl Source {
    pub(super) fn find(
        folder: &Path,
        model: &str,
        dict: &str,
        clip: &str,
        bones: &[Bone],
    ) -> Option<Self> {
        let file = names::dictionaries(model, dict)
            .iter()
            .map(|f| folder.join(f))
            .find(|p| p.is_file())?;
        let clip = if clip.is_empty() || clip.eq_ignore_ascii_case("null") {
            "roof"
        } else {
            clip
        };
        Some(Self {
            file,
            clip: clip.to_ascii_lowercase(),
            bones: bones.to_vec(),
        })
    }

    pub(super) fn convert(
        &self,
        dict: &str,
        rig: &[(String, u32, usize)],
        body: &[u8],
        table: usize,
    ) -> Result<Converted> {
        let mut motion = ycd::read(&self.file, &self.clip)?;
        let mut channels = Vec::new();
        let mut seen = HashSet::new();
        for track in &mut motion.tracks {
            // V tracks identify a joint by its tag. VI tracks use the joint's name hash.
            let mut matches = self.bones.iter().filter(|b| b.tag == track.bone as i64);
            let src = matches
                .next()
                .ok_or_else(|| format!("Missing source bone tag {}", track.bone))?;
            let mut targets = rig
                .iter()
                .enumerate()
                .filter(|(_, b)| b.0.eq_ignore_ascii_case(&src.name));
            let (i, target) = targets
                .next()
                .ok_or_else(|| format!("Missing converted joint {}", src.name))?;
            if matches.next().is_some() || targets.next().is_some() {
                return Err(format!("Ambiguous joint {}", src.name).into());
            }
            let parent = self
                .bones
                .get(src.parent as usize)
                .ok_or("Cannot animate the vehicle root")?;
            let mut ancestor = target.2;
            for _ in 0..rig.len() {
                let (name, _, next) = rig.get(ancestor).ok_or("Missing roof joint parent")?;
                if name.eq_ignore_ascii_case(&parent.name) {
                    break;
                }
                if !name.ends_with("_mover") || *next >= ancestor {
                    return Err(format!("Changed parent for {}", src.name).into());
                }
                ancestor = *next;
            }
            let start = table + i * 80;
            channels.push((i, track.joint_mask()));
            let joint = body.get(start..start + 80).ok_or("Truncated roof joint")?;
            track.bone = u(joint, 28);
            if !seen.insert((track.bone, track.rotation)) {
                return Err("Duplicate roof track".into());
            }
            let f = |offset| f32::from_bits(u(joint, offset));
            if (0..3).any(|k| {
                (src.scale.get_f64(k) - 1.).abs() > 1e-5 || (f(32 + k * 4) - 1.).abs() > 1e-5
            }) {
                return Err("Scaled roof joints are unsupported".into());
            }
            // Preserve the model-space trajectory when a window has gained a mover.
            let from = unit(std::array::from_fn(|k| src.rotation.get_f64(k) as f32))?;
            let to = unit(std::array::from_fn(|k| f(k * 4)))?;
            let correction = multiply(to, inverse(from));
            for key in &mut track.keys {
                if track.rotation {
                    *key = unit(multiply(correction, *key))?;
                } else {
                    let mut delta = [0.; 4];
                    for k in 0..3 {
                        delta[k] = key[k] - src.translation.get_f64(k) as f32;
                    }
                    let rotated = multiply(multiply(correction, delta), inverse(correction));
                    for k in 0..3 {
                        key[k] = f(16 + k * 4) + rotated[k];
                    }
                    if key[..3].iter().any(|x| !x.is_finite() || x.abs() > 1000.) {
                        return Err("Invalid roof translation".into());
                    }
                }
            }
        }
        Ok(Converted {
            bytes: encode(dict, "roof", motion)?,
            channels,
        })
    }
}
fn inverse([x, y, z, w]: Key) -> Key {
    [-x, -y, -z, w]
}
fn unit(v: Key) -> Result<Key> {
    let length = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if !length.is_finite() || length < 1e-6 {
        return Err("Invalid roof rotation".into());
    }
    // The packed rotation reconstructs W as the positive square root.
    Ok(v.map(|x| x / length.copysign(v[3])))
}
fn multiply([x, y, z, w]: Key, [a, b, c, d]: Key) -> Key {
    [
        w * a + x * d + y * c - z * b,
        w * b + y * d + z * a - x * c,
        w * c + z * d + x * b - y * a,
        w * d - x * a - y * b - z * c,
    ]
}
