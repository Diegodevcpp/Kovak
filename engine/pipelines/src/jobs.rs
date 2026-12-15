use crate::CacheKey;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
};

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
