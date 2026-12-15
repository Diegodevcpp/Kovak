use super::*;
use kovak_pipeline::memo::{Limits, Memo};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Barrier};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kovak-shader-reuse-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, SeqCst)
        ));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn cache(&self) -> Cache {
        Cache::open(&self.0).unwrap()
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

fn memo() -> Memo<kovak_pipeline::CacheKey, memory::Stored> {
    Memo::new(Limits {
        bytes: 1 << 20,
        entries: 32,
        flights: 16,
    })
}

fn shared(
    cache: &Cache,
    memo: &Memo<kovak_pipeline::CacheKey, memory::Stored>,
    translate: impl Fn(&[u8]) -> Result<HostShader, String> + Send + Sync,
) -> Result<Arc<memory::Stored>, String> {
    cached_shared(
        cache,
        "reuse-test",
        &[7; 32],
        false,
        false,
        &[9; 32],
        b"container",
        translate,
        Some(memo),
    )
}

#[test]
fn shared_dxil_hits_return_the_same_immutable_allocation() {
    let scratch = Scratch::new();
    let cache = scratch.cache();
    let memo = memo();
    let expected = super::tests::fixture();
    let first = shared(&cache, &memo, |_| Ok(expected.clone())).unwrap();
    let code = first.code();
    for _ in 0..100 {
        let reloaded = shared(&cache, &memo, |_| panic!("shared hit translated")).unwrap();
        assert!(Arc::ptr_eq(&code, &reloaded.code()));
        assert_eq!(reloaded.snapshot(), expected);
    }
    let owned = load(&cache, &memo, |_| panic!("owned hit translated")).unwrap();
    assert_eq!(owned.dxil, *code);
    memo.clear();
    assert_eq!(&*code, &expected.dxil);
}

#[test]
fn eviction_reloads_from_disk_without_reusing_mutated_owned_bytes() {
    let scratch = Scratch::new();
    let cache = scratch.cache();
    let memo = memo();
    let expected = super::tests::fixture();
    let first = shared(&cache, &memo, |_| Ok(expected.clone())).unwrap();
    let code = first.code();
    let mut owned = first.snapshot();
    owned.dxil.fill(99);
    memo.clear();
    let second = shared(&cache, &memo, |_| panic!("valid disk entry translated")).unwrap();
    assert!(!Arc::ptr_eq(&code, &second.code()));
    assert_eq!(second.snapshot(), expected);
    assert_eq!(&*code, &expected.dxil);
    assert_eq!(memo.stats().entries, 1);
}

#[test]
fn pressure_disables_retention_but_keeps_live_dxil_readers_valid() {
    let scratch = Scratch::new();
    let cache = scratch.cache();
    let memo = memo();
    let expected = super::tests::fixture();
    let code = shared(&cache, &memo, |_| Ok(expected.clone()))
        .unwrap()
        .code();
    memo.set_limits(Limits::disabled());
    assert_eq!(memo.stats().entries, 0);
    let new = shared(&cache, &memo, |_| panic!("disk path must remain available")).unwrap();
    assert_eq!(new.snapshot(), expected);
    assert_eq!(&*code, &expected.dxil);
    assert_eq!(memo.stats().entries, 0);
    memo.set_limits(Limits {
        bytes: 1 << 20,
        entries: 32,
        flights: 16,
    });
    shared(&cache, &memo, |_| panic!("disk path must remain available")).unwrap();
    assert_eq!(memo.stats().entries, 1);
}

fn load(
    cache: &Cache,
    memo: &Memo<kovak_pipeline::CacheKey, memory::Stored>,
    translate: impl Fn(&[u8]) -> Result<HostShader, String> + Send + Sync,
) -> Result<HostShader, String> {
    cached(
        cache,
        "reuse-test",
        &[7; 32],
        false,
        false,
        &[9; 32],
        b"container",
        translate,
        Some(memo),
    )
}

fn artifact(cache: &Cache) -> PathBuf {
    let input = [&[7u8; 32][..], &[0u8], &[0u8], &[9u8; 32][..], b"container"].concat();
    let converter = Translate {
        id: "reuse-test",
        translate: |_: &[u8]| -> Result<HostShader, String> { unreachable!() },
    };
    cache.path_for(&kovak_pipeline::CacheKey::new(&converter, &input))
}

#[test]
fn decoded_hot_result_avoids_disk_reads_and_cache_clear_restores_the_disk_path() {
    let scratch = Scratch::new();
    let cache = scratch.cache();
    let memo = memo();
    let expected = super::tests::fixture();
    assert_eq!(
        load(&cache, &memo, |_| Ok(expected.clone())).unwrap(),
        expected
    );
    let path = artifact(&cache);
    assert!(path.is_file());
    std::fs::remove_file(&path).unwrap();
    // A memory hit still serves a verified translation after the disk file
    // disappears. It never needs to execute the translator or decode again.
    assert_eq!(
        load(&cache, &memo, |_| panic!("memory hit tried the loader")).unwrap(),
        expected
    );
    assert!(!path.exists());
    memo.clear();
    assert_eq!(
        load(
            &cache,
            &memo,
            |_| Err("disk miss reaches translator".into())
        )
        .unwrap_err(),
        "converter reuse-test v3: disk miss reaches translator"
    );
    assert_eq!(memo.stats().entries, 0);
    assert_eq!(
        load(&cache, &memo, |_| Ok(expected.clone())).unwrap(),
        expected
    );
    assert!(path.is_file());
}

#[test]
fn a_disk_hit_is_validated_before_entering_memory() {
    let scratch = Scratch::new();
    let cache = scratch.cache();
    let first = memo();
    let expected = super::tests::fixture();
    load(&cache, &first, |_| Ok(expected.clone())).unwrap();
    let second = memo();
    assert_eq!(
        load(&cache, &second, |_| panic!("valid disk entry translated")).unwrap(),
        expected
    );
    let path = artifact(&cache);
    std::fs::write(&path, b"damaged artifact").unwrap();
    second.clear();
    let calls = AtomicUsize::new(0);
    assert_eq!(
        load(&cache, &second, |_| {
            calls.fetch_add(1, SeqCst);
            Ok(expected.clone())
        })
        .unwrap(),
        expected
    );
    assert_eq!(calls.load(SeqCst), 1);
    assert_eq!(decode(&std::fs::read(path).unwrap()), Some(expected));
}

#[test]
fn returned_shader_mutation_cannot_change_a_retained_translation() {
    let scratch = Scratch::new();
    let cache = scratch.cache();
    let memo = memo();
    let expected = super::tests::fixture();
    let mut first = load(&cache, &memo, |_| Ok(expected.clone())).unwrap();
    first.dxil.fill(0);
    first.user_data.clear();
    first.root_cbvs.clear();
    first.half_views.clear();
    assert_eq!(load(&cache, &memo, |_| panic!()).unwrap(), expected);
}

#[test]
fn all_translation_dimensions_remain_distinct_in_memory() {
    let scratch = Scratch::new();
    let cache = scratch.cache();
    let memo = memo();
    let calls = AtomicUsize::new(0);
    let cases = [
        ("normal", [1; 32], false, false, [2; 32], &b"first"[..]),
        ("quad", [1; 32], false, false, [2; 32], &b"first"[..]),
        ("normal", [3; 32], false, false, [2; 32], &b"first"[..]),
        ("normal", [1; 32], true, false, [2; 32], &b"first"[..]),
        ("normal", [1; 32], false, true, [2; 32], &b"first"[..]),
        ("normal", [1; 32], false, false, [4; 32], &b"first"[..]),
        ("normal", [1; 32], false, false, [2; 32], &b"second"[..]),
    ];
    for repeat in 0..2 {
        for (index, (id, build, wave, diagnostic, rules, input)) in cases.iter().enumerate() {
            let shader = cached(
                &cache,
                id,
                build,
                *wave,
                *diagnostic,
                rules,
                input,
                |_| {
                    assert_eq!(repeat, 0);
                    calls.fetch_add(1, SeqCst);
                    let mut shader = super::tests::fixture();
                    shader.dxil = vec![index as u8];
                    Ok(shader)
                },
                Some(&memo),
            )
            .unwrap();
            assert_eq!(shader.dxil, [index as u8]);
        }
    }
    assert_eq!(calls.load(SeqCst), cases.len());
    assert_eq!(memo.stats().entries, cases.len());
    assert_eq!(memo.stats().hits, cases.len() as u64);
}

#[test]
fn concurrent_pipeline_requests_share_one_translation_and_one_retained_result() {
    const N: usize = 12;
    let scratch = Scratch::new();
    let cache = scratch.cache();
    let memo = memo();
    let barrier = Barrier::new(N);
    let calls = AtomicUsize::new(0);
    let expected = super::tests::fixture();
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..N)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    load(&cache, &memo, |_| {
                        calls.fetch_add(1, SeqCst);
                        Ok(expected.clone())
                    })
                    .unwrap()
                })
            })
            .collect();
        for thread in threads {
            assert_eq!(thread.join().unwrap(), expected)
        }
    });
    assert_eq!(calls.load(SeqCst), 1);
    assert_eq!(memo.stats().entries, 1);
    assert_eq!(memo.stats().hits + memo.stats().joined, (N - 1) as u64);
}

#[test]
fn a_failed_translation_is_not_kept_and_can_be_retried() {
    let scratch = Scratch::new();
    let cache = scratch.cache();
    let memo = memo();
    assert!(load(&cache, &memo, |_| Err("unsupported program".into())).is_err());
    assert_eq!(memo.stats().entries, 0);
    assert_eq!(memo.stats().flights, 0);
    let expected = super::tests::fixture();
    assert_eq!(
        load(&cache, &memo, |_| Ok(expected.clone())).unwrap(),
        expected
    );
    assert_eq!(memo.stats().failures, 1);
}

#[test]
fn disabled_and_oversized_results_preserve_the_existing_disk_cache_behavior() {
    for limits in [
        Limits::disabled(),
        Limits {
            bytes: 1,
            entries: 1,
            flights: 1,
        },
    ] {
        let scratch = Scratch::new();
        let cache = scratch.cache();
        let memo = Memo::new(limits);
        let expected = super::tests::fixture();
        load(&cache, &memo, |_| Ok(expected.clone())).unwrap();
        assert_eq!(memo.stats().entries, 0);
        assert_eq!(
            load(&cache, &memo, |_| panic!("valid disk entry translated")).unwrap(),
            expected
        );
        std::fs::remove_file(artifact(&cache)).unwrap();
        assert!(
            load(&cache, &memo, |_| Err(
                "must retranslate without retained bytes".into()
            ))
            .is_err()
        );
    }
}

#[test]
fn corrupted_disk_repair_does_not_replace_good_memory_with_a_loader_error() {
    let scratch = Scratch::new();
    let cache = scratch.cache();
    let memo = memo();
    let expected = super::tests::fixture();
    load(&cache, &memo, |_| Ok(expected.clone())).unwrap();
    let path = artifact(&cache);
    std::fs::write(&path, b"bad").unwrap();
    assert_eq!(
        load(&cache, &memo, |_| Err("not called".into())).unwrap(),
        expected
    );
    memo.clear();
    assert!(load(&cache, &memo, |_| Err("failed repair".into())).is_err());
    assert_eq!(std::fs::read(path).unwrap(), b"bad");
    assert_eq!(memo.stats().entries, 0);
}
