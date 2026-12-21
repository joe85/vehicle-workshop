//! A coupe can bind both fixed side panes and unrelated fittings to one
//! chassis joint. Move only the two panes and matching inner skins.
use super::{limits, Face, Fragment, GeomView, NdArray, P};
use crate::hashes::{bone_tag, joaat};

const FIXED: [&str; 2] = ["window_quarter_lr", "window_quarter_rr"];
const MAIN: [&str; 4] = ["window_lf", "window_rf", "windscreen", "windscreen_r"];

fn paired(sides: &[Vec<Face>; 2], fronts: &[(P, P); 2]) -> bool {
    let mut centres = [[0.; 3]; 2];
    for (i, side) in sides.iter().enumerate() {
        if side.len() < 2 {
            return false;
        }
        let (lo, hi) = limits(side);
        let (front, top) = fronts[i];
        if (i == 0 && hi[0] > -0.35)
            || (i == 1 && lo[0] < 0.35)
            || !(0.14..0.85).contains(&(hi[1] - lo[1]))
            || !(0.12..0.55).contains(&(hi[2] - lo[2]))
            || (front[1] - hi[1]).abs() > 0.15
            || (front[2] - lo[2]).abs() > 0.15
            || (top[2] - hi[2]).abs() > 0.15
        {
            return false;
        }
        centres[i] = [0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5);
    }
    centres[0][0] *= -1.;
    (0..3).all(|k| (centres[0][k] - centres[1][k]).abs() < 0.03)
}

pub(super) fn split_shared_pair(src: &Fragment) -> Option<Fragment> {
    let d = &src.drawable;
    let bones = &d.skeleton.as_ref()?.bones;
    if d.lods.iter().flatten().count() != 1
        || src.children.len() > 253
        || src.groups.len() > 253
        || bones.len() > 254
        || !bones.iter().any(|b| b.name.starts_with("misc_"))
        || src.extras.get("quarter_glass_raw").is_some()
        || bones.iter().any(|b| {
            matches!(
                b.name.to_ascii_lowercase().as_str(),
                "door_dside_r" | "door_pside_r" | "window_lr" | "window_rr"
            ) || FIXED
                .iter()
                .any(|n| b.name.eq_ignore_ascii_case(n) || b.tag == bone_tag(n) as i64)
        })
    {
        return None;
    }
    let mut main = Vec::new();
    for name in MAIN {
        main.push(
            bones
                .iter()
                .position(|b| b.name.eq_ignore_ascii_case(name))?,
        );
    }
    let parts = super::surfaces(src)?;
    // Never overwrite an authored shatter map or any other pane assignment.
    if let Some(glass) = src.extras.get("vehicle_glass_windows") {
        let raw = glass.get("raw")?.as_bytes()?;
        let rows = super::super::window_collision::glass_records(raw, src.children.len())?;
        if rows.len() != main.len()
            || rows
                .iter()
                .any(|(_, _, r)| r[..48].iter().any(|&v| v != 0) || r[72..78] != [1, 0, 1, 0, 0, 0])
            || !main.iter().all(|&id| {
                rows.iter().any(|(i, draw, _)| {
                    src.children[*i].bone_tag == bones[id].tag && parts[id].draws == [*draw]
                })
            })
        {
            return None;
        }
    }
    if !main
        .iter()
        .all(|&i| parts[i].draws.len() == 1 && !parts[i].glass.is_empty())
    {
        return None;
    }
    let fronts = [0, 1].map(|i| limits(&parts[main[i]].glass));
    let mut candidate = None;
    for (i, b) in bones.iter().enumerate() {
        if !b.name.starts_with("misc_")
            || b.parent != 0
            || parts[i].draws.len() != 1
            || parts[i].glass.len() > 2048
            || src.children.iter().any(|c| c.bone_tag == b.tag)
            || bones.iter().any(|x| x.parent == i as i64)
        {
            continue;
        }
        let mut sides = [vec![], vec![]];
        for t in &parts[i].glass {
            sides[usize::from(t[0][0] > 0.)].push(*t);
        }
        if paired(&sides, &fronts) {
            if candidate.is_some() {
                return None;
            }
            candidate = Some(i);
        }
    }
    let old = candidate?;
    let mut f = src.clone();
    let model = f
        .drawable
        .lods
        .iter_mut()
        .flatten()
        .next()?
        .models
        .first_mut()?;
    for g in &mut model.geometries {
        let shader = d.shaders.get(g.shader_index as usize)?.name.as_deref();
        if shader != Some("vehicle_vehglass") && !super::pane_overlay(shader) {
            continue;
        }
        let Some(v) = GeomView::new(g) else { continue };
        if !v.palette.contains(&(old as i64)) {
            continue;
        }
        if v.k == 0 || v.bi.len() != v.count() * v.k || v.bw.len() != v.bi.len() {
            return None;
        }
        let mut mapped = vec![None; v.count()];
        for (j, &p) in v.positions.iter().enumerate() {
            if v.max_weight(j) != 255 || *v.palette.get(v.dominant(j) as usize)? != old as i64 {
                continue;
            }
            // A tint surface is offset slightly inward from the glass. The
            // same draw may also contain headlights and dashboard lenses.
            if parts[old]
                .glass
                .iter()
                .flatten()
                .any(|q| (0..3).all(|k| (p[k] - q[k]).abs() <= 0.004))
            {
                mapped[j] = Some(usize::from(p[0] > 0.));
            }
        }
        if mapped.iter().all(Option::is_none) {
            continue;
        }
        if v.faces.iter().any(|&[a, b, c]| {
            a.max(b).max(c) >= mapped.len() || mapped[a] != mapped[b] || mapped[a] != mapped[c]
        }) {
            return None;
        }
        let palette = g.bone_palette.as_mut()?;
        let first = palette.len();
        if first + 2 > 256 {
            return None;
        }
        palette.extend([bones.len() as i64, bones.len() as i64 + 1]);
        let mut indices: Vec<_> = v.bi.iter().map(|&k| k as u16).collect();
        for (j, side) in mapped.into_iter().enumerate() {
            if let Some(side) = side {
                indices[j * v.k + v.argmax(j)] = (first + side) as u16;
            }
        }
        let a = g.vertices.blend_indices.as_mut()?;
        *a = NdArray::from_u16(a.shape.clone(), &indices);
    }
    for name in FIXED {
        let mut b = bones[old].clone();
        b.name = name.into();
        b.name_hash = joaat(name) as i64;
        b.tag = bone_tag(name) as i64;
        f.drawable.skeleton.as_mut()?.bones.push(b);
    }
    f.extras.remove("vehicle_glass_windows");
    Some(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_two_mirrored_panes_behind_the_doors() {
        let fronts = [([0., -0.4, 0.7], [0., 0.5, 1.1]); 2];
        let pane = |x| {
            let a = [x, -1., 0.72];
            let b = [x, -0.43, 0.72];
            let c = [x, -0.43, 1.08];
            let d = [x, -1., 1.08];
            vec![[a, b, c], [a, c, d]]
        };
        assert!(paired(&[pane(-0.7), pane(0.7)], &fronts));
        assert!(!paired(&[pane(-0.7), vec![]], &fronts));
        assert!(!paired(&[pane(-0.7), pane(0.5)], &fronts));
        let mut crossing = pane(0.7);
        crossing[0][1][0] = -0.7;
        assert!(!paired(&[pane(-0.7), crossing], &fronts));
        let forward = [([0., 0.1, 0.7], [0., 1., 1.1]); 2];
        assert!(!paired(&[pane(-0.7), pane(0.7)], &forward));
    }

    #[test]
    #[ignore = "set COUPE_YFT to a coupe with tinted quarter panes on one shared joint"]
    fn shared_tinted_quarters_get_independent_damage() {
        let src = crate::gta5::read_yft(std::env::var("COUPE_YFT").unwrap()).unwrap();
        let f = super::super::recover(&src.fragment, &mut Default::default()).unwrap();
        let raw = f
            .extras
            .get("recovered_glass_raw")
            .unwrap()
            .as_bytes()
            .unwrap();
        let rows =
            super::super::super::window_collision::glass_records(raw, f.children.len()).unwrap();
        assert_eq!(rows.len(), 6);
        let parts = super::super::surfaces(&f).unwrap();
        let bones = &f.drawable.skeleton.as_ref().unwrap().bones;
        for name in MAIN.into_iter().chain(FIXED) {
            let id = bones.iter().position(|b| b.name == name).unwrap();
            let (_, draw, r) = rows
                .iter()
                .find(|(i, _, _)| f.children[*i].bone_tag == bones[id].tag)
                .unwrap();
            assert!(r.len() > 112);
            assert_eq!(parts[id].draws, [*draw]);
            assert!(!parts[id].solid.is_empty() && !parts[id].has_body_mesh);
        }
        assert!(split_shared_pair(&f).is_none());
    }
}
