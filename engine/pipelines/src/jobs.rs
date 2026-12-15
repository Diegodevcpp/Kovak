use crate::CacheKey;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
};

/// Independently opened handles to one directory share the same job gates.
/// Only weak references remain after all handles to a cache are closed.
pub(crate) fn shared(root: &std::path::Path) -> Arc<Jobs> {
    use std::path::PathBuf;
    use std::sync::OnceLock;
    static REGISTRY: OnceLock<Mutex<HashMap<PathBuf, Weak<Jobs>>>> = OnceLock::new();
    let mut registry = REGISTRY
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(jobs) = registry.get(root).and_then(Weak::upgrade) {
        return jobs;
    }
    registry.retain(|_, jobs| jobs.strong_count() != 0);
    let jobs = Arc::new(Jobs::default());
    registry.insert(root.to_path_buf(), Arc::downgrade(&jobs));
    jobs
}

/// Cloned cache handles share work for the same conversion while unrelated
/// inputs remain parallel. Weak entries never retain finished conversions.
#[derive(Debug, Default)]
pub(crate) struct Jobs(Mutex<HashMap<CacheKey, Weak<Mutex<()>>>>);

impl Jobs {
    pub(crate) fn acquire(&self, key: CacheKey) -> Arc<Mutex<()>> {
        let mut jobs = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(job) = jobs.get(&key).and_then(Weak::upgrade) {
            return job;
        }
        if jobs.len() >= 512 {
            jobs.retain(|_, job| job.strong_count() != 0);
        }
        let job = Arc::new(Mutex::new(()));
        jobs.insert(key, Arc::downgrade(&job));
        job
    }
}
