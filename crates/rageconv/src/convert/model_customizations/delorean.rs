//! The DMC-12's two glass surfaces share one window joint, but only
//! the small toll window slides. Keep the surround on the gull-wing door.
use crate::gta6::island_indices;

type Triangle = [[f32; 3]; 3];

pub(crate) fn surround(faces: &[Triangle]) -> Option<Vec<usize>> {
    let mut fixed = vec![];
    let mut inset = false;
    for piece in island_indices(faces) {
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for p in piece.iter().flat_map(|&i| faces[i]) {
            for j in 0..3 {
                lo[j] = lo[j].min(p[j]);
                hi[j] = hi[j].max(p[j]);
            }
        }
        let width = hi[1] - lo[1];
        let height = hi[2] - lo[2];
        if !(0.65..0.71).contains(&lo[2]) {
            return None;
        }
        if (0.57..0.65).contains(&width) && (0.13..0.16).contains(&height) {
            inset = true;
        } else if (0.95..1.1).contains(&width) && (0.29..0.34).contains(&height) {
            fixed.extend(piece);
        } else {
            return None;
        }
    }
    (inset && !fixed.is_empty()).then_some(fixed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separate_the_lower_inset_only_when_both_pieces_are_present() {
        let surround_face = [
            [0.83, -0.62, 0.67],
            [0.83, 0.40, 0.67],
            [0.58, -0.62, 0.985],
        ];
        let inset = [[0.83, -0.41, 0.68], [0.83, 0.20, 0.68], [0.75, 0.10, 0.824]];
        assert_eq!(surround(&[inset, surround_face]), Some(vec![1]));
        assert_eq!(surround(&[surround_face]), None);
        assert_eq!(surround(&[inset]), None);
    }
}
