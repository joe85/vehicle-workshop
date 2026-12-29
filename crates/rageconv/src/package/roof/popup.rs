//! Reuse an otherwise idle convertible controller for shared or paired lamp hinges.
use super::*;
use super::super::clip::{encode, Motion, Track};

pub(in crate::package) fn angle(source: &Path, id: &str) -> Option<f32> {
    let xml = fs::read_to_string(source.join("handling.meta")).ok()?;
    let xml = rageconv::gta5::meta_xml(&xml);
    let doc = roxmltree::Document::parse(&xml).ok()?;
    let mut rows = doc.descendants().filter(|node| {
        node.has_tag_name("Item")
            && !id.is_empty()
            && text(*node, "handlingName").eq_ignore_ascii_case(id)
    });
    let row = rows.next()?;
    let mut fields = row
        .children()
        .filter(|node| node.has_tag_name("fPopUpLightRotation"));
    let degrees: f32 = fields.next()?.attribute("value")?.parse().ok()?;
    (rows.next().is_none() && fields.next().is_none() && degrees > 0. && degrees <= 90.)
        .then_some(degrees)
}

#[derive(Debug)]
pub(in crate::package) struct Shared {
    pub name: String,
    pub degrees: f32,
    // Some exporters tilt the complete lamp down with its lid. Other
    // exporters store the emitter already aimed straight ahead.
    keep_aim: bool,
}

fn pitch_limit(drawable: &rageconv::ir::Drawable, tag: i64) -> Option<f32> {
    let mut limits = drawable
        .extras
        .get("joints")?
        .get("rotation_limits")?
        .as_seq()?
        .iter()
        .filter(|l| l.get("bone_id").and_then(|v| v.as_int()) == Some(tag as i128));
    let limit = limits.next()?;
    let min = limit.get("min")?.as_seq()?;
    let max = limit.get("max")?.as_seq()?;
    if limits.next().is_some()
        || min.len() != 3
        || max.len() != 3
        || !min
            .iter()
            .chain(&max[1..])
            .all(|v| v.as_f64().is_some_and(|x| x.abs() < 0.001))
    {
        return None;
    }
    let angle = max[0].as_f64()?.to_degrees() as f32;
    (8.0..=90.).contains(&angle).then_some(angle)
}

pub(in crate::package) fn shared(
    drawable: &rageconv::ir::Drawable,
    handling: Option<f32>,
) -> Option<Shared> {
    use rageconv::skeleton::{derive::worlds_any, la};
    let bones = &drawable.skeleton.as_ref()?.bones;
    let index = |name: &str| bones.iter().position(|b| b.name.eq_ignore_ascii_case(name));
    let lamps = [index("headlight_l")?, index("headlight_r")?];
    let parent = usize::try_from(bones[lamps[0]].parent).ok()?;
    let joint = bones.get(parent)?;
    if joint.parent != index("chassis")? as i64 || bones[lamps[1]].parent != parent as i64 {
        return None;
    }
    let name = joint.name.to_lowercase();
    let degrees = match name.as_str() {
        "light_cover" => handling.or_else(|| pitch_limit(drawable, joint.tag))?,
        "door_dside_r" | "door_pside_r" | "scoop" => {
            if index("light_cover").is_some() {
                return None;
            }
            pitch_limit(drawable, joint.tag)?
        }
        _ => return None,
    };
    let worlds = worlds_any(bones).ok()?;
    let pivot = la::trans(&worlds[parent]);
    let [l, r] = lamps.map(|i| la::trans(&worlds[i]));
    // A rear door, a sunroof and actual headlight covers can all have
    // rotation limits. Only a centred transverse axis at the nose qualifies.
    if pivot[1] < 0.6
        || pivot[0].abs() > 0.20
        || worlds[parent][0][0] < 0.98
        || l[0] > -0.15
        || r[0] < 0.15
        || (l[0] + r[0]).abs() > 0.10
        || (l[1] - r[1]).abs() > 0.08
        || (l[2] - r[2]).abs() > 0.08
        || ![l, r]
            .iter()
            .all(|p| (0.02..0.6).contains(&(p[1] - pivot[1])) && (p[2] - pivot[2]).abs() < 0.4)
    {
        return None;
    }
    if name != "light_cover"
        && !rageconv::convert::popup::housing_children(drawable, parent, [l, r])
    {
        return None;
    }
    let tilted = lamps.map(|i| worlds[i][2][1] < -0.15);
    if tilted[0] != tilted[1] {
        return None;
    }
    Some(Shared {
        name,
        degrees,
        keep_aim: !tilted[0],
    })
}

pub(in crate::package) fn convert(
    dict: &str,
    motion: &Shared,
    rig: &[(String, u32, usize)],
    body: &[u8],
    table: usize,
) -> Result<Converted> {
    let joint = |name: &str| -> Result<usize> {
        let mut found = rig.iter().enumerate().filter(|(_, b)| b.0 == name);
        let (index, _) = found.next().ok_or_else(|| format!("Missing {name}"))?;
        if found.next().is_some() {
            return Err(format!("Ambiguous {name}").into());
        }
        Ok(index)
    };
    let hinge = joint(&motion.name)?;
    let chassis = joint("chassis")?;
    if rig[hinge].2 != chassis {
        return Err("Unexpected headlight hinge parent".into());
    }
    let mut tracks = Vec::new();
    let mut channels = Vec::new();
    for name in [
        motion.name.as_str(),
        "headlight_l",
        "headlight_r",
        "headlight_hi_l",
        "headlight_hi_r",
    ] {
        if name.starts_with("headlight_hi_") && !rig.iter().any(|b| b.0 == name) {
            continue;
        }
        let index = joint(name)?;
        // Newer lamp layouts assign separate high beams to the fixed bumper.
        // Older conversions put both emitters on the moving pod.
        if name.starts_with("headlight_hi_")
            && (rig[index].2 == chassis
                || rig
                    .get(rig[index].2)
                    .is_some_and(|b| b.0 == "bumper_f" && b.2 == chassis))
        {
            continue;
        }
        if index != hinge && rig[index].2 != hinge {
            return Err(format!("{name} is not attached to the lamp hinge").into());
        }
        if index != hinge && !motion.keep_aim {
            continue;
        }
        let at = table + index * 80;
        let row = body.get(at..at + 80).ok_or("Missing headlight joint")?;
        let bind = unit(std::array::from_fn(|k| f32::from_bits(u(row, k * 4))))?;
        let mut keys = Vec::new();
        for frame in 0..=18 {
            let t = frame as f32 / 18.;
            let half = motion.degrees.to_radians() * 0.5 * t * t * (3. - 2. * t);
            let pitch = [half.sin(), 0., 0., half.cos()];
            // Rotate the assembly. Cancel its pitch in the emitters' local
            // frames so the beams still hit the road when the lamps rise.
            keys.push(unit(if index == hinge {
                multiply(bind, pitch)
            } else {
                multiply(inverse(pitch), bind)
            })?);
        }
        let track = Track {
            bone: u(row, 28),
            rotation: true,
            keys,
        };
        channels.push((index, track.joint_mask()));
        tracks.push(track);
    }
    Ok(Converted {
        bytes: encode(
            dict,
            "roof",
            Motion {
                duration: 0.6,
                tracks,
            },
        )?,
        channels,
    })
}

// Orbit the two lens centres around the inferred hinges, retaining axial travel.
pub(in crate::package) fn paired(
    plan: &rageconv::convert::popup::Pods,
    dict: &str,
    rig: &[(String, u32, usize)],
    body: &[u8],
    table: usize,
) -> Result<Converted> {
    let mut tracks = Vec::new();
    let mut channels = Vec::new();
    for (name, hinge) in ["vw_pod_l", "vw_pod_r"].into_iter().zip(&plan.hinges) {
        let (axis, pivot, slide) = (hinge.axis, hinge.pivot, hinge.slide);
        let i = rig
            .iter()
            .position(|b| b.0 == name && b.2 == 0)
            .ok_or("Missing headlight pod joint")?;
        let at = table + i * 80;
        let row = body
            .get(at..at + 80)
            .ok_or("Truncated headlight pod joint")?;
        let bone = u(row, 28);
        let origin = [0, 1, 2].map(|k| f32::from_bits(u(row, 16 + k * 4)));
        let mut delta = [0.; 4];
        for k in 0..3 {
            delta[k] = origin[k] - pivot[k];
        }
        let mut rotations = Vec::new();
        let mut positions = Vec::new();
        for frame in 0..=18 {
            let t = frame as f32 / 18.;
            let t = t * t * (3. - 2. * t);
            let (s, c) = (hinge.radians * 0.5 * t).sin_cos();
            let q = unit([s * axis[0], s * axis[1], s * axis[2], c])?;
            let mut pos = multiply(multiply(q, delta), inverse(q));
            for k in 0..3 {
                pos[k] += pivot[k] + axis[k] * slide * t;
            }
            rotations.push(q);
            positions.push(pos);
        }
        channels.push((i, 0x77));
        tracks.push(Track {
            bone,
            rotation: true,
            keys: rotations,
        });
        tracks.push(Track {
            bone,
            rotation: false,
            keys: positions,
        });
    }
    Ok(Converted {
        bytes: encode(
            dict,
            "roof",
            Motion {
                duration: 0.6,
                tracks,
            },
        )?,
        channels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_a_unique_matching_handling_row() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let meta = temp.path().join("handling.meta");
        let row = |value| {
            format!(
                r#"<Item><handlingName>NSX</handlingName><fPopUpLightRotation value="{value}"/></Item>"#
            )
        };
        for bad in ["0", "-3", "91", "NaN", "bad"] {
            fs::write(&meta, row(bad))?;
            assert_eq!(angle(temp.path(), "nsx"), None);
        }
        fs::write(&meta, row("21"))?;
        assert_eq!(angle(temp.path(), "nsx"), Some(21.));
        assert_eq!(angle(temp.path(), "other"), None);
        fs::write(&meta, format!("<root>{}{}</root>", row("21"), row("22")))?;
        assert_eq!(angle(temp.path(), "nsx"), None);
        Ok(())
    }

    #[test]
    fn a_repurposed_rear_door_requires_a_front_hinge_and_a_pitch_limit() {
        use rageconv::ir::{Bone, Drawable, Skeleton};
        use rageconv::value::{Dict, NdArray, Value};
        let bone = |name: &str, parent, at: [f32; 3]| Bone {
            name: name.into(),
            parent,
            tag: if parent == 0 { 42 } else { 0 },
            translation: NdArray::from_f32(vec![3], &at),
            rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
            scale: NdArray::from_f32(vec![3], &[1.; 3]),
            ..Default::default()
        };
        let mut d = Drawable::default();
        d.skeleton = Some(Skeleton {
            bones: vec![
                bone("chassis", -1, [0.; 3]),
                bone("door_dside_r", 0, [0., 1.9, 0.]),
                bone("headlight_l", 1, [-0.52, 0.12, -0.13]),
                bone("headlight_r", 1, [0.52, 0.12, -0.13]),
            ],
            ..Default::default()
        });
        assert!(shared(&d, Some(50.)).is_none());
        let limit = |angles: [f64; 3]| {
            let row = |a: [f64; 3]| Value::List(a.map(Value::Float).into());
            let mut entry = Dict::new();
            entry.set("bone_id", 42_i64);
            entry.set("min", row([0.; 3]));
            entry.set("max", row(angles));
            let mut joints = Dict::new();
            joints.set("rotation_limits", Value::List(vec![Value::Dict(entry)]));
            Value::Dict(joints)
        };
        d.extras.set("joints", limit([0., 0., 1.]));
        assert!(shared(&d, None).is_none());
        d.extras.set("joints", limit([40_f64.to_radians(), 0., 0.]));
        assert_eq!(shared(&d, Some(50.)).unwrap().degrees, 40.);
        d.skeleton.as_mut().unwrap().bones[1].translation =
            NdArray::from_f32(vec![3], &[0., -0.8, 0.]);
        assert!(shared(&d, None).is_none());
    }

    #[test]
    fn only_animate_the_hinge_and_its_children() -> Result<()> {
        let mut rig = vec![];
        let mut body = vec![0; 6 * 80];
        for (i, name) in [
            "chassis",
            "light_cover",
            "headlight_l",
            "headlight_r",
            "headlight_hi_l",
            "headlight_hi_r",
        ]
        .into_iter()
        .enumerate()
        {
            rig.push((name.to_owned(), 0, if i == 2 || i == 3 { 1 } else { 0 }));
            put(&mut body, i * 80 + 12, 1f32.to_bits());
            put(&mut body, i * 80 + 28, j(name));
        }
        let motion = Shared {
            name: "light_cover".into(),
            degrees: 21.,
            keep_aim: true,
        };
        let clip = convert("va_example", &motion, &rig, &body, 0)?;
        assert_eq!(clip.channels, [(1, 7), (2, 7), (3, 7)]);
        assert_eq!(u(&clip.bytes, 16 + 0x68), j("va_example"));
        rig.push(("bumper_f".into(), 0, 0));
        rig[4].2 = 6;
        rig[5].2 = 6;
        assert_eq!(
            convert("va_example", &motion, &rig, &body, 0)?.channels,
            clip.channels
        );
        rig[4].2 = 1;
        rig[5].2 = 1;
        assert_eq!(
            convert("va_example", &motion, &rig, &body, 0)?
                .channels
                .len(),
            5
        );
        rig[2].2 = 0;
        assert!(convert("va_example", &motion, &rig, &body, 0).is_err());
        Ok(())
    }
}
