//! Body YFTs belong to one conversion. Inspection is serial, so only the
//! immutable shader source needs to be shared between level workers.
use super::pipeline::LevelSpec;
use crate::{container::rsc7::Rsc7, ir::Fragment};
use std::{
    cell::OnceCell,
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone)]
pub(super) struct Body {
    pub fragment: Fragment,
    pub rsc: Arc<Rsc7>,
}

impl Body {
    pub fn read(path: &Path) -> Result<Self, String> {
        let parsed = crate::gta5::read_yft(path)?;
        // Drop the reader's coverage claims and duplicate virtual/physical
        // buffers. Translation only needs the original bytes for shaders.
        Ok(Self {
            fragment: parsed.fragment,
            rsc: Arc::new(parsed.rsc),
        })
    }
}

type Source = OnceCell<Result<Body, String>>;

pub struct BodySources(BTreeMap<PathBuf, Source>);

impl BodySources {
    pub fn new(files: &[String]) -> Self {
        Self(
            files
                .iter()
                .map(|s| (PathBuf::from(s), Source::new()))
                .collect(),
        )
    }

    pub(super) fn get(&self, path: &Path) -> Result<&Body, String> {
        let slot = self
            .0
            .get(path)
            .ok_or_else(|| format!("Unknown body source {}", path.display()))?;
        slot.get_or_init(|| Body::read(path))
            .as_ref()
            .map_err(Clone::clone)
    }

    pub fn fragment(&self, path: impl AsRef<Path>) -> Result<&Fragment, String> {
        Ok(&self.get(path.as_ref())?.fragment)
    }

    /// Planning has inspected every file. Give the last consumer the original
    /// fragment. Earlier levels sharing that file need independent edits.
    pub(super) fn into_jobs(
        mut self,
        plan: Vec<LevelSpec>,
    ) -> Result<Vec<(LevelSpec, Body)>, String> {
        let mut jobs = Vec::with_capacity(plan.len());
        let mut remaining = plan.into_iter();
        while let Some(spec) = remaining.next() {
            let path = Path::new(&spec.source);
            let body = if remaining.as_slice().iter().any(|s| s.source == spec.source) {
                self.get(path)?.clone()
            } else {
                self.0
                    .remove(path)
                    .and_then(Source::into_inner)
                    .ok_or_else(|| format!("Unplanned body source {}", path.display()))??
            };
            jobs.push((spec, body));
        }
        Ok(jobs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::pipeline::plan_levels;

    #[test]
    fn levels_share_raw_pages_but_edit_independent_fragments() {
        let files = vec![String::from("test.yft")];
        let sources = BodySources::new(&files);
        let mut fragment = Fragment::default();
        fragment.name = Some("original".into());
        let original = fragment.name.as_ref().unwrap().as_ptr();
        let body = Body {
            fragment,
            rsc: Arc::default(),
        };
        assert!(sources.0[Path::new(&files[0])].set(Ok(body)).is_ok());
        let plan = plan_levels(&files, false, &mut |_| Ok(vec![0, 1, 2])).unwrap();
        let mut jobs = sources.into_jobs(plan).unwrap();
        assert_eq!(jobs.len(), 3);
        let (_, last) = jobs.pop().unwrap();
        assert_eq!(last.fragment.name.as_ref().unwrap().as_ptr(), original);
        assert_eq!(Arc::strong_count(&last.rsc), 3);
        jobs[0].1.fragment.name.as_mut().unwrap().clear();
        assert_eq!(jobs[1].1.fragment.name.as_deref(), Some("original"));
        assert_eq!(last.fragment.name.as_deref(), Some("original"));
    }
}
