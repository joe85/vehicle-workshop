//! One joint list for all detail files of a car.
//!
//! The game builds the skeleton of a spawned car from one of its files and addresses the joints of every file by number.
//! The three files of each stock car have the same joints. GTA V cars can have a different model in each file. Joints
//! that are derived from the model then differ, and the game crashes on the first number past the end.
use crate::convert::lamps::SPARE;
use crate::ir::{Bone, Skeleton};
use crate::value::Value;

#[derive(Clone, Debug)]
pub struct SharedRig {
    pub skeleton: Skeleton,
    /// Joint limits of the first file.
    pub limits: Option<Value>,
    /// Measured once on the finest file, including when a lower LOD omits the rim.
    pub(crate) steering_rim: Option<crate::convert::driver::Rim>,
}

/// The place of an own joint in the shared list. A lamp joint of the author can have lost its light in another file.
fn find(shared: &[Bone], own: &[Bone], i: usize) -> Option<usize> {
    fn plain(name: &str) -> &str {
        name.strip_suffix(SPARE).unwrap_or(name)
    }
    let name = &own[i].name;
    let same = |b: &Bone| b.name.eq_ignore_ascii_case(name);
    if shared.get(i).is_some_and(same) {
        return Some(i);
    }
    let alike = |b: &Bone| plain(&b.name).eq_ignore_ascii_case(plain(name));
    shared.iter().position(same).or_else(|| shared.iter().position(alike))
}

impl SharedRig {
    /// Adds the joints of another file that the list does not have yet. Returns the place of each of them.
    pub fn add(&mut self, own: &[Bone]) -> Result<Vec<usize>, String> {
        let shared = &mut self.skeleton.bones;
        let mut places: Vec<Option<usize>> = (0..own.len()).map(|i| find(shared, own, i)).collect();
        while places.contains(&None) {
            let next = (0..own.len()).find_map(|i| {
                let parent = usize::try_from(own[i].parent).ok()?;
                Some((i, (*places.get(parent)?)?)).filter(|_| places[i].is_none())
            });
            let (i, parent) = next.ok_or("The detail files have different root joints")?;
            places[i] = Some(shared.len());
            shared.push(Bone { parent: parent as i64, inverse_bind: None, ..own[i].clone() });
        }
        Ok(places.into_iter().flatten().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rig(bones: &[(&str, i64)]) -> Vec<Bone> {
        bones.iter().map(|&(name, parent)| Bone { name: name.into(), parent, ..Default::default() }).collect()
    }

    fn shared(bones: &[(&str, i64)]) -> SharedRig {
        SharedRig { skeleton: Skeleton { bones: rig(bones), ..Default::default() }, limits: None, steering_rim: None }
    }

    fn names(rig: &SharedRig) -> Vec<(&str, i64)> {
        rig.skeleton.bones.iter().map(|b| (b.name.as_str(), b.parent)).collect()
    }

    #[test]
    fn joints_keep_their_place_and_new_ones_follow() {
        let mut list = shared(&[("chassis", -1), ("bonnet", 0), ("bonnet_latch", 1), ("boot", 0)]);
        // The parent of boot_lock comes after it.
        let own = rig(&[("chassis", -1), ("Bonnet", 0), ("boot_lock", 3), ("boot", 0)]);
        assert_eq!(list.add(&own).unwrap(), [0, 1, 4, 3]);
        let expected = [("chassis", -1), ("bonnet", 0), ("bonnet_latch", 1), ("boot", 0), ("boot_lock", 3)];
        assert_eq!(names(&list), expected);
        assert_eq!(list.add(&own).unwrap(), [0, 1, 4, 3]);
        assert_eq!(names(&list), expected);
    }

    #[test]
    fn a_lamp_joint_without_light_is_the_same_joint() {
        let mut list = shared(&[
            ("chassis", -1),
            ("taillight_l_spare", 0),
            ("indicator_lf_spare", 0),
            ("bumper_f", 0),
            ("indicator_lf", 3),
        ]);
        let own = rig(&[("chassis", -1), ("taillight_l", 0), ("indicator_lf", 0), ("bumper_f", 0)]);
        assert_eq!(list.add(&own).unwrap(), [0, 1, 4, 3]);
        assert_eq!(list.skeleton.bones.len(), 5);
    }

    #[test]
    fn repeated_names_keep_their_own_place() {
        let mut list = shared(&[("chassis", -1), ("misc_a", 0), ("misc_a", 0)]);
        let own = rig(&[("chassis", -1), ("misc_a", 0), ("misc_a", 0)]);
        assert_eq!(list.add(&own).unwrap(), [0, 1, 2]);
    }

    #[test]
    fn another_root_is_an_error() {
        assert!(shared(&[("chassis", -1)]).add(&rig(&[("body", -1)])).is_err());
    }
}
