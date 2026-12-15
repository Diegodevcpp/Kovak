//! Decoded translations retained for nearby pipeline reloads. The disk
//! remains authoritative on a memory miss and every disk entry validates.

use super::HostShader;
use kovak_pipeline::{
    CacheKey,
    memo::{Limits, Memo},
};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub(super) struct Stored {
    metadata: HostShader,
    dxil: Arc<[u8]>,
}

impl Stored {
    pub(super) fn new(mut shader: HostShader) -> Self {
        let dxil = std::mem::take(&mut shader.dxil).into();
        Self {
            metadata: shader,
            dxil,
        }
    }

    pub(super) fn snapshot(&self) -> HostShader {
        let mut shader = self.metadata.clone();
        shader.dxil = self.dxil.to_vec();
        shader
    }

    pub(super) fn code(&self) -> Arc<[u8]> {
        self.dxil.clone()
    }

    pub(super) fn cost(&self) -> usize {
        cost(&self.metadata)
            .saturating_add(self.dxil.len())
            .saturating_add(size_of::<Arc<[u8]>>() + 2 * size_of::<usize>())
    }
}

const DEFAULT_MB: usize = 16;
const MAX_MB: usize = 256;

fn limits(value: Option<&str>) -> Limits {
    let mb = value
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(DEFAULT_MB)
        .min(MAX_MB);
    Limits {
        bytes: mb * (1 << 20),
        entries: if mb == 0 { 0 } else { 512 },
        flights: 64,
    }
}

pub(super) fn cache() -> &'static Memo<CacheKey, Stored> {
    struct Manager {
        memo: Memo<CacheKey, Stored>,
        pressure: Mutex<kovak_pipeline::memo::budget::Poll>,
        started: Instant,
    }
    static CACHE: OnceLock<Manager> = OnceLock::new();
    let manager = CACHE.get_or_init(|| {
        let limits = limits(std::env::var("KOVAK_SHADER_MEMORY_MB").ok().as_deref());
        tracing::info!(
            mb = limits.bytes >> 20,
            entries = limits.entries,
            "decoded shader cache: bounded RAM reuse"
        );
        Manager {
            memo: Memo::new(limits),
            pressure: Mutex::new(kovak_pipeline::memo::budget::Poll::new(
                limits,
                Duration::from_secs(1),
            )),
            started: Instant::now(),
        }
    });
    // Only one caller samples, at most once a second. A concurrent caller
    // skips optional upkeep instead of blocking pipeline creation.
    if let Ok(mut pressure) = manager.pressure.try_lock() {
        if let Some(limits) = pressure.sample(manager.started.elapsed(), available_memory) {
            manager.memo.set_limits(limits);
            tracing::debug!(
                paused = pressure.paused(),
                "decoded shader cache: RAM headroom transition"
            );
        }
    }
    &manager.memo
}

#[cfg(windows)]
fn available_memory() -> Option<(u64, u64)> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: initialized output with the required structure size.
    (unsafe { GlobalMemoryStatusEx(&mut status) } != 0)
        .then_some((status.ullAvailPageFile, status.ullAvailPhys))
}

#[cfg(not(windows))]
fn available_memory() -> Option<(u64, u64)> {
    None
}

fn bytes<T>(items: &Vec<T>) -> usize {
    items.capacity().saturating_mul(size_of::<T>())
}

/// Count allocated capacities, not just initialized lengths. Entry count
/// separately bounds keys, links, Arc headers, and allocator bookkeeping.
pub(super) fn cost(shader: &HostShader) -> usize {
    [
        size_of::<HostShader>(),
        bytes(&shader.dxil),
        bytes(&shader.user_data),
        bytes(&shader.samplers),
        bytes(&shader.static_samplers),
        bytes(&shader.root_cbvs),
        bytes(&shader.root_srvs),
        bytes(&shader.root_uavs),
        bytes(&shader.root_indexed_views),
        bytes(&shader.half_views),
        bytes(&shader.constant_reads),
        bytes(&shader.slot_views),
    ]
    .into_iter()
    .fold(0usize, usize::saturating_add)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_code_keeps_one_payload_and_owned_snapshots_are_independent() {
        let original = super::super::tests::fixture();
        let stored = Stored::new(original.clone());
        assert!(stored.metadata.dxil.is_empty());
        assert_eq!(stored.metadata.dxil.capacity(), 0);
        let first = stored.code();
        let second = stored.code();
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(&*first, &original.dxil);
        let mut snapshot = stored.snapshot();
        assert_eq!(snapshot, original);
        snapshot.dxil.fill(0);
        snapshot.half_views.clear();
        assert_eq!(stored.snapshot(), original);
        assert_eq!(&*first, &original.dxil);
    }

    #[test]
    fn shared_payload_stays_valid_after_the_retention_entry_is_evicted() {
        let memo = Memo::new(Limits {
            bytes: 1 << 20,
            entries: 1,
            flights: 1,
        });
        let original = super::super::tests::fixture();
        let retained = memo
            .get_or_load(1u8, || {
                let stored = Stored::new(original.clone());
                let cost = stored.cost();
                Ok((stored, cost))
            })
            .unwrap();
        let code = retained.code();
        drop(retained);
        memo.clear();
        assert_eq!(&*code, &original.dxil);
        assert_eq!(memo.stats().bytes, 0);
        assert_eq!(memo.stats().entries, 0);
    }

    #[test]
    fn shared_storage_accounts_for_code_once_and_for_all_metadata_capacity() {
        let original = super::super::tests::fixture();
        let length = original.dxil.len();
        let stored = Stored::new(original);
        let overhead = size_of::<Arc<[u8]>>() + 2 * size_of::<usize>();
        assert_eq!(stored.cost(), cost(&stored.metadata) + length + overhead);
    }

    #[test]
    fn memory_limit_is_bounded_and_zero_disables_retention() {
        assert_eq!(limits(None).bytes, 16 << 20);
        assert_eq!(limits(Some("invalid")).bytes, 16 << 20);
        assert_eq!(limits(Some(" 32 ")).bytes, 32 << 20);
        assert_eq!(limits(Some("100000")).bytes, 256 << 20);
        assert_eq!(limits(Some("0")).bytes, 0);
        assert_eq!(limits(Some("0")).entries, 0);
        assert_eq!(limits(Some("-1")).bytes, 16 << 20);
    }

    #[test]
    fn unused_vector_capacity_is_part_of_the_budget() {
        let mut shader = super::super::tests::fixture();
        let initial = cost(&shader);
        let old = shader.dxil.capacity();
        shader.dxil.reserve(8192);
        assert_eq!(cost(&shader) - initial, shader.dxil.capacity() - old);
        let old = shader.user_data.capacity();
        let before = cost(&shader);
        shader.user_data.reserve(100);
        assert_eq!(
            cost(&shader) - before,
            (shader.user_data.capacity() - old) * size_of::<super::super::UserData>()
        );
    }
}
