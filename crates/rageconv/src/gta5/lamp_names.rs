//! Misspelled lamp bones.
//!
//! GTA V switches a lamp by the number in its vertices, so nobody notices a wrong bone name there, and authors write
//! `tailight_l` or `breaklight_r`. GTA VI finds the light by the name of the bone.
use crate::ir::Bone;

const LAMPS: [&str; 5] = ["headlight", "taillight", "brakelight", "reversinglight", "indicator"];
/// Endings of the names of lamp bones: sides and corners.
const PLACES: [&str; 7] = ["l", "r", "m", "lf", "rf", "lr", "rr"];

/// Gives lamp bones with a small spelling mistake their right name.
pub(super) fn repair(bones: &mut [Bone]) {
    for i in 0..bones.len() {
        // A car that has the right name too means another bone.
        let free = |name: &String| !bones.iter().any(|b| b.name.eq_ignore_ascii_case(name));
        if let Some(name) = right_name(&bones[i].name).filter(free) {
            bones[i].name = name;
        }
    }
}

fn right_name(name: &str) -> Option<String> {
    let name = name.to_ascii_lowercase();
    let (lamp, place) = name.rsplit_once('_').filter(|(_, place)| PLACES.contains(place))?;
    // A number is no slip: authors count further lamps with it.
    if LAMPS.contains(&lamp) || lamp.contains(|c: char| c.is_ascii_digit()) {
        return None;
    }
    LAMPS.iter().find(|right| one_mistake(lamp.as_bytes(), right.as_bytes())).map(|right| format!("{right}_{place}"))
}

/// Whether one letter is wrong, missing or too many, or the letters are in a wrong order.
fn one_mistake(a: &[u8], b: &[u8]) -> bool {
    let same = |a: &[u8], b: &[u8]| a.iter().zip(b).take_while(|(a, b)| a == b).count();
    let start = same(a, b);
    let (a, b) = (&a[start..], &b[start..]);
    let end = a.iter().rev().zip(b.iter().rev()).take_while(|(a, b)| a == b).count();
    if a.len().max(b.len()) - end <= 1 {
        return true;
    }
    let sorted = |x: &[u8]| {
        let mut x = x.to_vec();
        x.sort_unstable();
        x
    };
    sorted(a) == sorted(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_mistakes_are_repaired() {
        for (wrong, right) in [
            ("tailight_l", "taillight_l"),
            ("Tailllight_R", "taillight_r"),
            ("breaklight_m", "brakelight_m"),
            ("reversingslight_r", "reversinglight_r"),
            ("headligth_l", "headlight_l"),
            ("indicater_lf", "indicator_lf"),
        ] {
            assert_eq!(right_name(wrong).as_deref(), Some(right));
        }
    }

    #[test]
    fn no_name_is_given_twice() {
        let mut bones = ["tailight_l", "Taillight_L", "tailight_r", "taillightt_r"]
            .map(|name| Bone { name: name.into(), ..Default::default() });
        repair(&mut bones);
        assert_eq!(bones.map(|b| b.name), ["tailight_l", "Taillight_L", "taillight_r", "taillightt_r"]);
    }

    #[test]
    fn other_names_stay() {
        for name in [
            "taillight_l", "Taillight_L", "doorlight_lf", "drlight_lf", "rearlight", "rearlight_l", "lights_rr", "foglight_l",
            "taillight2_l", "extralight_1", "tailight", "tailight_x", "light_r", "platelight", "boot",
        ] {
            assert_eq!(right_name(name), None, "{name}");
        }
    }
}
