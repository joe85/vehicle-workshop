//! The game's own vehicles hang their breakable groups on one group for the
//! `chassis` joint. Some GTA V cars have no such group: each part is a root
//! and only the simplified copies of the body are there.
use super::{attach, group, Bone, ConversionReport, Fragment, NdArray, Value};

/// GTA V group parents are bytes, and 255 means none.
fn parentless(parent: i64) -> bool {
    parent == -1 || parent == 255
}

/// The joint that a group moves with.
fn joint(f: &Fragment, bones: &[Bone], group: usize) -> Option<usize> {
    let child = f.children.iter().find(|c| c.group_index == group as i64)?;
    bones.iter().position(|b| b.tag == child.bone_tag)
}

/// The joints above `id`, nearest first.
fn above(bones: &[Bone], id: usize) -> impl Iterator<Item = usize> + '_ {
    let up = |id: &usize| {
        let parent = usize::try_from(bones[*id].parent).ok()?;
        // Parents come first, which also ends a damaged chain.
        (parent < *id).then_some(parent)
    };
    std::iter::successors(up(&id), up)
}

/// The group of the nearest joint above `id`, as in the game's own vehicles.
pub(super) fn group_above(f: &Fragment, bones: &[Bone], id: usize) -> Option<i64> {
    above(bones, id)
        .find_map(|j| (0..f.groups.len()).find(|&g| joint(f, bones, g) == Some(j)))
        .map(|g| g as i64)
}

/// Whether `group` hangs on `other`, directly or through other groups.
fn hangs_on(f: &Fragment, group: usize, other: usize) -> bool {
    let up = |g: &usize| usize::try_from(f.groups.get(*g)?.parent_index).ok();
    std::iter::successors(Some(group), up)
        .take(f.groups.len())
        .any(|g| g == other)
}

/// A group for joint `id` below the chassis. It takes over the parts of the
/// joints below it, such as the window of a door that had no part of its own.
pub(super) fn joint_group(f: &mut Fragment, name: &str, id: usize) -> Option<i64> {
    let bones = f.drawable.skeleton.as_ref()?.bones.clone();
    let below: Vec<_> = (1..f.groups.len())
        .filter(|&g| f.groups[g].parent_index == 0)
        .filter(|&g| joint(f, &bones, g).is_some_and(|j| above(&bones, j).any(|b| b == id)))
        .collect();
    let new = group(f, name, 0);
    for g in below {
        f.groups[g].parent_index = new;
    }
    Some(new)
}

/// The child with the best stand-in for the body: `chassis_lowlod` has the
/// same outline as the chassis in most cars, `chassis_dummy` is a plain box.
fn body_copy(f: &Fragment, bones: &[Bone]) -> Option<usize> {
    let shapes = &f.bound.as_ref()?.children;
    let copies = f.children.iter().enumerate().filter(|(_, c)| {
        bones.iter().any(|b| {
            b.tag == c.bone_tag
                && b.parent == 0
                && b.name.to_ascii_lowercase().starts_with("chassis_")
        })
    });
    copies
        .max_by(|(i, a), (j, b)| {
            let mesh = |i: usize| shapes[i].kind == "geometry";
            mesh(*i).cmp(&mesh(*j)).then(a.mass.total_cmp(&b.mass))
        })
        .map(|(i, _)| i)
}

/// Adds the chassis child as a copy of `copy`, with its weight. Cars that
/// have both count both in the weight and inertia of the whole.
fn add_chassis(f: &mut Fragment, copy: usize, tag: i64) -> Option<usize> {
    let bound = f.bound.as_ref()?;
    let (shape, place) = (bound.children[copy].clone(), bound.transforms[copy].clone());
    let mass = f.children[copy].mass;
    let new = group(f, "chassis", -1);
    attach(f, shape, place, mass, tag, new)?;
    let old = f.archetype.get("mass").and_then(Value::as_f64);
    if let Some(old) = old.filter(|m| *m > 0.) {
        let ratio = (old + mass) / old;
        f.archetype.set("mass", old + mass);
        if let Some(inertia) = f.archetype.get("inertia_tensor").and_then(Value::as_nd) {
            let scaled: Vec<_> = inertia
                .as_f64_vec()
                .iter()
                .map(|v| (v * ratio) as f32)
                .collect();
            let scaled = NdArray::from_f32(inertia.shape.clone(), &scaled);
            f.archetype.set("inertia_tensor", Value::Nd(scaled));
        }
    }
    Some(new as usize)
}

/// Moves `first` to the front of the groups, which keep their order otherwise.
fn put_first(f: &mut Fragment, first: usize) {
    let moved = f.groups.remove(first);
    f.groups.insert(0, moved);
    let place = |g: i64| match usize::try_from(g) {
        Ok(g) if g == first => 0,
        Ok(g) if g < first => g as i64 + 1,
        _ => g,
    };
    for g in &mut f.groups {
        g.parent_index = place(g.parent_index);
    }
    for c in &mut f.children {
        c.group_index = place(c.group_index);
    }
}

/// `src` with every group below one for the chassis joint, or `None` when it
/// is like that already or has no body shape to use.
pub(in crate::gta6) fn under_chassis(
    src: &Fragment,
    report: &mut ConversionReport,
) -> Option<Fragment> {
    let bones = &src.drawable.skeleton.as_ref()?.bones;
    let bound = src.bound.as_ref()?;
    let count = src.children.len();
    // Byte indices, one of which means none, with room for the chassis.
    if count > 253
        || src.groups.len() > 253
        || bound.kind != "composite"
        || bound.children.len() != count
        || bound.transforms.len() != count
        || !bones.first()?.name.eq_ignore_ascii_case("chassis")
    {
        return None;
    }
    let roots: Vec<_> = (0..src.groups.len())
        .filter(|&g| parentless(src.groups[g].parent_index))
        .collect();
    let body = src
        .children
        .iter()
        .find(|c| c.bone_tag == bones[0].tag)
        .map(|c| c.group_index as usize);
    if roots == [0] && body == Some(0) {
        return None;
    }
    let mut f = src.clone();
    let chassis = match body {
        Some(group) => group,
        None => {
            let Some(copy) = body_copy(src, bones) else {
                report.add(
                    "unsupported",
                    "physics",
                    "The car has no body collision, so its parts stay separate",
                );
                return None;
            };
            let name = &bones
                .iter()
                .find(|b| b.tag == src.children[copy].bone_tag)?
                .name;
            report.add(
                "approximation",
                "physics",
                format!("The car has no chassis collision; its {name} collision stands in"),
            );
            add_chassis(&mut f, copy, bones[0].tag)?
        }
    };
    f.groups.get_mut(chassis)?.parent_index = -1;
    let mut moved = 0;
    for &root in roots.iter().filter(|&&g| g != chassis) {
        let parent = joint(&f, bones, root)
            .and_then(|id| group_above(&f, bones, id))
            .filter(|&g| !hangs_on(&f, g as usize, root));
        f.groups[root].parent_index = parent.unwrap_or(chassis as i64);
        moved += 1;
    }
    put_first(&mut f, chassis);
    report.add(
        "approximation",
        "physics",
        format!("Hung {moved} separate parts on the chassis or a part below it"),
    );
    Some(f)
}

#[cfg(test)]
mod tests {
    use super::super::{matrix, shape, XYZ};
    use super::*;
    use crate::ir::{Bound, FragmentGroup, Skeleton};

    const JOINTS: [(&str, i64); 6] = [
        ("chassis", -1),
        ("chassis_lowlod", 0),
        ("chassis_dummy", 0),
        ("door_dside_f", 0),
        ("window_lf", 3),
        ("boot", 0),
    ];

    /// A car with one part, weighing 10, for each of `parts`: a joint and the
    /// part that it hangs on.
    fn car(parts: &[(&str, i64)]) -> Fragment {
        let mut f = Fragment::default();
        let bone = |(i, (name, parent)): (usize, &(&str, i64))| Bone {
            tag: 100 + i as i64,
            name: (*name).into(),
            parent: *parent,
            ..Default::default()
        };
        f.drawable.skeleton = Some(Skeleton {
            bones: JOINTS.iter().enumerate().map(bone).collect(),
            ..Default::default()
        });
        f.bound = Some(Bound {
            kind: "composite".into(),
            ..Default::default()
        });
        for (name, parent) in parts {
            let id = JOINTS.iter().position(|(n, _)| n == name).unwrap();
            let g = group(&mut f, name, *parent);
            let place = matrix([0.; 3], XYZ);
            attach(&mut f, shape([1., 2., 0.5]), place, 10., 100 + id as i64, g).unwrap();
        }
        f.archetype.set("mass", 10. * parts.len() as f64);
        let inertia = NdArray::from_f32(vec![3], &[6., 3., 9.]);
        f.archetype.set("inertia_tensor", Value::Nd(inertia));
        f
    }

    /// Each part with the name of the one that it hangs on.
    fn tree(f: &Fragment) -> Vec<(&str, &str)> {
        let name =
            |g: i64| usize::try_from(g).map_or("-", |g| f.groups[g].name.as_deref().unwrap());
        for c in &f.children {
            let id = usize::try_from(c.bone_tag - 100).unwrap();
            assert_eq!(name(c.group_index), JOINTS[id].0);
        }
        let row = |(i, g): (usize, &FragmentGroup)| (name(i as i64), name(g.parent_index));
        f.groups.iter().enumerate().map(row).collect()
    }

    fn rooted(f: &Fragment) -> Option<Fragment> {
        under_chassis(f, &mut ConversionReport::default())
    }

    #[test]
    fn separate_parts_hang_on_a_copy_of_the_body() {
        let src = car(&[
            ("boot", 255),
            ("window_lf", 255),
            ("chassis_dummy", 255),
            ("chassis_lowlod", 255),
        ]);
        let f = rooted(&src).unwrap();
        assert_eq!(
            tree(&f),
            [
                ("chassis", "-"),
                ("boot", "chassis"),
                ("window_lf", "chassis"),
                ("chassis_dummy", "chassis"),
                ("chassis_lowlod", "chassis"),
            ]
        );
        // Shatter maps name their window by child, so those keep their place.
        let mut pairs = src.children.iter().zip(&f.children);
        assert!(pairs.all(|(a, b)| a.bone_tag == b.bone_tag));
        assert_eq!(f.children.last().unwrap().mass, 10.);
        assert_eq!(f.archetype.get("mass").unwrap().as_f64(), Some(50.));
        let inertia = f.archetype.get("inertia_tensor").unwrap();
        assert_eq!(inertia.as_nd().unwrap().as_f64_vec(), [7.5, 3.75, 11.25]);
        assert!(rooted(&f).is_none());
    }

    #[test]
    fn the_body_outline_is_a_better_copy_than_the_box() {
        for order in [
            ["chassis_dummy", "chassis_lowlod"],
            ["chassis_lowlod", "chassis_dummy"],
        ] {
            let mut src = car(&order.map(|n| (n, -1)));
            let lowlod = order.iter().position(|n| *n == "chassis_lowlod").unwrap();
            src.bound.as_mut().unwrap().children[lowlod].kind = "geometry".into();
            src.children[1 - lowlod].mass = 40.;
            let f = rooted(&src).unwrap();
            assert_eq!(f.bound.as_ref().unwrap().children[2].kind, "geometry");
        }
    }

    #[test]
    fn a_window_moves_with_its_door() {
        let src = car(&[("window_lf", 255), ("chassis", 255), ("door_dside_f", 255)]);
        let f = rooted(&src).unwrap();
        assert_eq!(
            tree(&f),
            [
                ("chassis", "-"),
                ("window_lf", "door_dside_f"),
                ("door_dside_f", "chassis"),
            ]
        );

        let mut f = car(&[("chassis", 255), ("window_lf", 0), ("boot", 0)]);
        assert_eq!(joint_group(&mut f, "door_dside_f", 3), Some(3));
        assert_eq!([1, 2, 3].map(|g| f.groups[g].parent_index), [3, 0, 0]);
    }

    #[test]
    fn a_chassis_below_another_part_comes_first() {
        let src = car(&[("boot", 255), ("chassis", 0), ("door_dside_f", 1)]);
        assert_eq!(
            tree(&rooted(&src).unwrap()),
            [
                ("chassis", "-"),
                ("boot", "chassis"),
                ("door_dside_f", "chassis"),
            ]
        );
        // This door hangs on its window, which can't hang on the door as well.
        let src = car(&[("window_lf", 255), ("chassis", 0), ("door_dside_f", 0)]);
        assert_eq!(
            tree(&rooted(&src).unwrap()),
            [
                ("chassis", "-"),
                ("window_lf", "chassis"),
                ("door_dside_f", "window_lf"),
            ]
        );
    }

    #[test]
    fn other_cars_stay_as_they_are() {
        let usual = car(&[("chassis", 255), ("door_dside_f", 0), ("window_lf", 1)]);
        assert!(rooted(&usual).is_none());
        let bodiless = car(&[("boot", 255), ("door_dside_f", 255)]);
        let mut report = ConversionReport::default();
        assert!(under_chassis(&bodiless, &mut report).is_none());
        assert_eq!(report.items.len(), 1);
    }
}
