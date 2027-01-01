//! Retain only verified destination folders until the batch is published,
//! retried or dismissed. Neither names nor paths from the webview own files.
use super::{err, Result};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
};
use tempfile::TempDir;

#[path = "../../../shared/rebuild.rs"]
mod staging;

struct Package {
    dir: TempDir,
    receipt: staging::Rebuilt,
}

#[derive(Default)]
pub(super) struct Rebuilds(Mutex<HashMap<(String, String), Arc<Package>>>);

impl Rebuilds {
    pub fn convert(
        &self,
        run: String,
        root: &Path,
        name: String,
        build: impl FnOnce(&str) -> Result<String>,
    ) -> Result<()> {
        let store = staging::store(root).map_err(err)?;
        let dir = tempfile::Builder::new()
            .prefix(staging::PREFIX)
            .tempdir_in(store)
            .map_err(err)?;
        let folder = dir.path().file_name().unwrap().to_str().unwrap().to_owned();
        let checked = build(&folder)?;
        let receipt = staging::Rebuilt {
            name: name.clone(),
            folder,
            checked,
        };
        self.0
            .lock()
            .map_err(err)?
            .insert((run, name), Arc::new(Package { dir, receipt }));
        Ok(())
    }

    pub fn install(
        &self,
        run: &str,
        root: &Path,
        names: &[String],
        publish: impl FnOnce(&[&staging::Rebuilt]) -> Result<super::RebuiltBatch>,
    ) -> Result<super::RebuiltBatch> {
        let store = staging::store(root).map_err(err)?;
        // Keep the directories alive without holding the mutex during registration.
        let packages = {
            let pending = self.0.lock().map_err(err)?;
            names
                .iter()
                .map(|name| {
                    let p = pending
                        .get(&(run.to_owned(), name.clone()))
                        .ok_or_else(|| {
                            format!("Rebuild {name} again. The staged package is unavailable.")
                        })?;
                    if p.dir.path() != staging::folder(&store, &p.receipt.folder).map_err(err)? {
                        return Err("The VISE folder changed during this rebuild.".into());
                    }
                    Ok(p.clone())
                })
                .collect::<Result<Vec<_>>>()?
        };
        let receipts: Vec<_> = packages.iter().map(|p| &p.receipt).collect();
        let batch = publish(&receipts)?;
        let mut pending = self.0.lock().map_err(err)?;
        for name in batch
            .installed
            .iter()
            .chain(batch.failed.iter().map(|(name, _)| name))
        {
            pending.remove(&(run.to_owned(), name.clone()));
        }
        Ok(batch)
    }

    pub fn discard(&self, run: &str) {
        if let Ok(mut pending) = self.0.lock() {
            pending.retain(|(id, _), _| id != run);
        }
    }

    pub fn clear(&self) {
        if let Ok(mut pending) = self.0.lock() {
            pending.clear();
        }
    }
}

#[tauri::command]
pub(super) fn discard_rebuilt(rebuild_id: String, state: tauri::State<'_, Rebuilds>) {
    state.discard(&rebuild_id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RebuiltBatch;
    use std::fs;

    #[test]
    fn concurrent_workers_keep_only_retryable_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("mods/stream/vehicles");
        fs::create_dir_all(&root).unwrap();
        let store = staging::store(&root).unwrap();
        let state = Rebuilds::default();
        let names = ["a_gta5", "b_gta5", "c_gta5"].map(String::from);
        let start = std::sync::Barrier::new(names.len());
        std::thread::scope(|s| {
            let (state, root, start, store) = (&state, &root, &start, &store);
            for name in &names {
                s.spawn(move || {
                    start.wait();
                    state
                        .convert("run".into(), root, name.clone(), |folder| {
                            fs::write(store.join(folder).join("test"), name).unwrap();
                            Ok(name.clone())
                        })
                        .unwrap();
                });
            }
        });
        assert_eq!(fs::read_dir(&store).unwrap().count(), 3);
        assert!(state
            .install("another", &root, &names, |_| panic!())
            .is_err());
        assert!(state
            .install("run", &root, &names, |_| Err("game opened".into()))
            .is_err());
        assert_eq!(fs::read_dir(&store).unwrap().count(), 3);
        state
            .install("run", &root, &names, |items| {
                for (item, name) in items.iter().zip(&names) {
                    assert_eq!(&item.name, name);
                    assert_eq!(
                        fs::read_to_string(store.join(&item.folder).join("test")).unwrap(),
                        item.checked
                    );
                }
                Ok(RebuiltBatch {
                    installed: vec![names[0].clone()],
                    failed: vec![(names[1].clone(), "bad".into())],
                    stopped: Some("stopped".into()),
                    warning: None,
                })
            })
            .unwrap();
        assert_eq!(fs::read_dir(&store).unwrap().count(), 1);
        state.discard("run");
        assert_eq!(fs::read_dir(&store).unwrap().count(), 0);
        assert!(state
            .convert("run".into(), &root, names[0].clone(), |_| Err(
                "failed".into()
            ))
            .is_err());
        assert_eq!(fs::read_dir(&store).unwrap().count(), 0);
    }
}
