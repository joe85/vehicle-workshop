//! Model-specific conversions. Match the source name and verify the
//! expected layout before changing a vehicle. Never replace a roof clip.
pub(super) mod delorean;
mod ruiner;


use super::popup::{Hinge, Pods, Point, Reflectors};
use crate::ir::Drawable;
use std::collections::BTreeMap;

pub fn popup_pods(base: &str, drawable: &Drawable) -> Option<Pods> {
    if base.eq_ignore_ascii_case("ruiner") {
        return ruiner::detect(drawable);
    }
    None
}

pub fn lamp_samples(
    pods: &Pods,
    positions: &mut BTreeMap<String, [f32; 3]>,
    strips: &mut BTreeMap<String, Vec<[f32; 3]>>,
) {
    if let Reflectors::Custom(PodTreatment::Ruiner(bounds)) = &pods.reflectors {
        ruiner::lamp_samples(bounds, positions, strips);
    }
}

#[derive(Debug, Clone)]
pub(crate) enum PodTreatment {
    Ruiner([[Point; 2]; 2]),
}

impl PodTreatment {
    pub(super) fn apply(
        &self,
        d: &mut Drawable,
        pods: [usize; 2],
        hinges: &[Hinge; 2],
    ) -> Result<(), String> {
        match self {
            Self::Ruiner(bounds) => ruiner::apply(d, pods, hinges, bounds),
        }
    }
}
