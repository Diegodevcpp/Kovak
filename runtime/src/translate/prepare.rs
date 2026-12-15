//! Offline shader preparation. Scan large files in windows and send distinct
//! containers to workers as they are decoded. Only the scanner owns the hash set.
use std::collections::HashSet;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::Result;
use kovak_hle::modules::d3d12x;
use kovak_pipeline::execution::{Priority, WorkQueue};
use kovak_shader::HwStage;
use kovak_shader::emit::{self, host};

use super::{VertexStubs, check_pipeline, lock, open_host, worker_threads};

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum PrepareMode {
    /// Translate shaders without the additional D3D12 pipeline checks.
    Fast,
    /// Also warm compute and shaders from previously drawn graphics pipelines.
    Balanced,
    /// Request a host pipeline for every successfully translated shader.
    Full,
}

impl PrepareMode {
    fn wants_pipeline(self, stage: HwStage, drawn: bool) -> bool {
        match self {
            Self::Fast => false,
            Self::Balanced => matches!(stage, HwStage::Cs) || drawn,
            Self::Full => true,
        }
    }
}

const MAX_BYTES: usize = 256 << 20;

#[derive(Default)]
struct Stats {
    done: usize,
    skipped: usize,
    pipelines: usize,
    failed_pipelines: usize,
    shader_time: Duration,
    pipeline_time: Duration,
    total: Option<usize>,
}

impl Stats {
    // Fast mode, policy exclusions and failed translations never attempt a
    // pipeline. A driver rejection does not undo a successful translation.
    fn record_pipeline(&mut self, made: Option<bool>) {
        match made {
            Some(true) => self.pipelines += 1,
            Some(false) => self.failed_pipelines += 1,
            None => {}
        }
    }

    // The total is exact only at EOF. Serialize progress with completions so
    // delayed workers cannot move the launcher's counter backwards.
    fn report(&self) {
        if let Some(total) = self.total {
            println!("PROGRESS {}/{total}", self.done);
            let _ = std::io::stdout().flush();
        }
    }
}

// An inaccessible game file is skippable. Running out of memory means
// preparation is incomplete and must surface to the launcher.
fn check_read(path: &std::path::Path, result: std::io::Result<()>) -> Result<bool> {
    match result {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::OutOfMemory => {
            Err(anyhow::Error::new(error).context(format!(
                "out of memory scanning shaders in {}", path.display()
            )))
        }
        Err(error) => {
            eprintln!("Shader preparation: could not read {}: {error}", path.display());
            Ok(false)
        }
    }
}

fn scan(
    paths: &[PathBuf],
    mut submit: impl FnMut(Vec<u8>, blake3::Hash) -> Result<()>,
    mut report: impl FnMut(usize, usize),
) -> Result<(usize, Duration, usize)> {
    let mut hashing = Duration::ZERO;
    let mut unreadable = 0;
    let mut seen = HashSet::new();
    let mut last = Instant::now();
    let mut files = 0;
    for entry in paths.iter().flat_map(walkdir::WalkDir::new) {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                let path = error.path().map_or_else(|| PathBuf::from("<unknown>"), PathBuf::from);
                let error = error.into_io_error().unwrap_or_else(|| std::io::Error::other("directory traversal failed"));
                unreadable += usize::from(!check_read(&path, Err(error))?);
                continue;
            }
        };
        if !entry.file_type().is_file() { continue; }
        match entry.metadata() {
            Ok(meta) if meta.len() <= super::MAX_FILE => {},
            Ok(_) => continue,
            Err(error) => {
                let error = error.into_io_error().unwrap_or_else(|| std::io::Error::other("metadata lookup failed"));
                unreadable += usize::from(!check_read(entry.path(), Err(error))?);
                continue;
            }
        }
        files += 1;
        let mut tick = |unique| {
            if last.elapsed() >= Duration::from_secs(2) {
                report(files, unique);
                last = Instant::now();
            }
        };
        // Keep skipping unreadable files. A stopped worker queue, however,
        // must interrupt this file and propagate its original error.
        let mut submitted = Ok(());
        let read = super::discovery::visit(entry.path(), |bytes| {
            let before = Instant::now();
            let hash = blake3::hash(&bytes);
            let fresh = seen.insert(hash);
            hashing += before.elapsed();
            if fresh {
                submitted = submit(bytes.into_owned(), hash);
            }
            tick(seen.len());
            submitted.is_ok()
        });
        submitted?;
        unreadable += usize::from(!check_read(entry.path(), read)?);
        tick(seen.len());
    }
    Ok((seen.len(), hashing, unreadable))
}

// Limit the initial pool, not the current slots: the existing queue can
// grow active concurrency again if memory headroom improves during a scan.
fn fast_prepare_workers(jobs: Option<usize>, logical: usize) -> usize {
    jobs.unwrap_or(logical).clamp(1, logical.clamp(1, 24))
}

pub fn prepare_shaders(paths: Vec<PathBuf>, mode: PrepareMode, jobs: Option<usize>) -> Result<()> {
    let pipelines = mode != PrepareMode::Fast;
    let paths = crate::default_paths(paths)?;
    let cfg = kovak_core::Config::load()?;
    let cache_dir = cfg.cache_subdir("shaders")?;
    d3d12x::use_shader_cache(cache_dir.clone());
    d3d12x::shader_replace::open().map_err(anyhow::Error::msg)?;
    if !pipelines {
        d3d12x::prepare_host_for_cache();
    }
    let device =
        open_host(pipelines, kovak_gpu::shader_cache::pipeline_host)?.map(|h| (h, host::stub_ps()));

    println!("cache_dir    {}", cache_dir.display());
    println!(
        "host         wave32={} view_heap_limit={} view_title_limit={}",
        kovak_shader::emit::host_uses_wave32(),
        kovak_shader::emit::view_heap_limit(),
        kovak_shader::emit::view_title_limit()
    );
    println!("containers   scanning for shaders");
    let _ = std::io::stdout().flush();

    let logical = std::thread::available_parallelism().map_or(4, |n| n.get());
    // This pool starts before discovery, so unlike a batch it cannot cap
    // an excessive --jobs value by the number of containers in advance.
    let amd = emit::host_is_amd();
    let threads = if pipelines {
        worker_threads(jobs, logical, true, amd, |n| n)
    } else {
        fast_prepare_workers(jobs, logical)
    };
    let slots = || kovak_gpu::pipeline::compile_slots(threads);
    let queue: WorkQueue<(Vec<u8>, bool)> = WorkQueue::new(4096);
    let stats = Mutex::new(Stats::default());
    let start = Instant::now();
    let drawn = if mode == PrepareMode::Balanced {
        kovak_gpu::pipeline::drawn_shaders_to_prepare()
    } else {
        HashSet::new()
    };
    let history = start.elapsed();
    let mut blocked = Duration::ZERO;
    let ((total, hashing, unreadable), discovery) = std::thread::scope(|scope| -> Result<_> {
        let _producer = queue.producer();
        super::spawn_workers(scope, threads, || {
            let _worker = queue.worker();
            let mut stubs = VertexStubs::default();
            while let Some(work) = queue.take(&slots) {
                let (bytes, used) = &*work;
                let before = Instant::now();
                let shader = d3d12x::warm_container(bytes);
                let shader_time = before.elapsed();
                let mut pipeline_time = Duration::ZERO;
                let mut made = None;
                if let (Ok(shader), Some(device)) = (&shader, &device)
                    && mode.wants_pipeline(shader.stage, *used)
                    && (!amd
                        || !kovak_gpu::pipeline::left_out_on_amd(
                            &blake3::hash(bytes).to_hex()[..16],
                        ))
                {
                    let before = Instant::now();
                    made = Some(check_pipeline(device, shader, &mut stubs).is_ok());
                    pipeline_time = before.elapsed();
                }
                drop(work);
                let mut s = lock(&stats);
                s.done += 1;
                s.skipped += usize::from(shader.is_err());
                s.record_pipeline(made);
                s.shader_time += shader_time;
                s.pipeline_time += pipeline_time;
                if s.done.is_multiple_of(64) || s.total == Some(s.done) {
                    s.report();
                }
            }
        })?;
        let counts = scan(
            &paths,
            |bytes, hash| {
                let used = !drawn.is_empty() && drawn.contains(&hash.to_hex()[..16]);
                let before = Instant::now();
                // Keep the queue small when pressure has throttled workers.
                let budget = if slots() <= 2 {
                    MAX_BYTES / 8
                } else {
                    MAX_BYTES
                };
                let cost = bytes.capacity();
                let priority = if used {
                    Priority::Interactive
                } else {
                    Priority::Normal
                };
                queue.push((bytes, used), cost, priority, budget)?;
                blocked += before.elapsed();
                Ok(())
            },
            |files, unique| {
                println!(
                    "containers   scanning for shaders (files scanned: {files}, unique shaders: {unique}, processed: {})",
                    lock(&stats).done
                );
                let _ = std::io::stdout().flush();
            },
        )?;
        let mut s = lock(&stats);
        s.total = Some(counts.0);
        s.report();
        Ok((counts, start.elapsed().saturating_sub(blocked + history)))
    })?;

    let s = stats.into_inner().unwrap();
    let delivery = queue.stats();
    tracing::debug!(
        peak_bytes = delivery.peak_bytes,
        peak_jobs = delivery.peak_jobs,
        completed = delivery.completed,
        cancelled = delivery.cancelled,
        "offline shader delivery completed"
    );
    if s.failed_pipelines != 0 {
        eprintln!(
            "Shader preparation: {} pipeline checks failed. These pipelines may need to compile during play.",
            s.failed_pipelines,
        );
    }
    let (hits, misses) = d3d12x::shader_cache_stats();
    println!(
        "timing       wall_ms={} scan_ms={} dedup_ms={} enqueue_ms={} shader_worker_ms={} pipeline_worker_ms={} workers={threads} mode={mode:?} history_ms={}",
        start.elapsed().as_millis(),
        discovery.as_millis(),
        hashing.as_millis(),
        blocked.as_millis(),
        s.shader_time.as_millis(),
        s.pipeline_time.as_millis(),
        history.as_millis(),
    );
    println!(
        "prepared     {}/{total} shaders ({hits} cached, {misses} newly translated, {} pipelines, {} skipped, {} failed pipelines, {unreadable} unreadable inputs)",
        s.done - s.skipped,
        s.pipelines,
        s.skipped,
        s.failed_pipelines,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kovak_shader::Container;

    #[test]
    fn pipeline_counts_separate_failures_from_skips() {
        let mut s = Stats::default();
        for result in [None, Some(false), Some(true), None, Some(true)] {
            s.record_pipeline(result);
        }
        assert_eq!((s.pipelines, s.failed_pipelines, s.skipped), (2, 1, 0));
    }

    #[test]
    fn modes_select_only_the_requested_host_work() {
        use PrepareMode::*;
        assert!(!Fast.wants_pipeline(HwStage::Cs, true));
        assert!(Balanced.wants_pipeline(HwStage::Cs, false));
        assert!(Balanced.wants_pipeline(HwStage::Vs, true));
        assert!(!Balanced.wants_pipeline(HwStage::Vs, false));
        assert!(!Balanced.wants_pipeline(HwStage::Ms, false));
        assert!(Full.wants_pipeline(HwStage::Ms, false));
    }

    #[test]
    fn legacy_flags_and_mode_selection_are_unambiguous() {
        use clap::Parser;
        let parse = |args: &[&str]| {
            crate::Cli::try_parse_from(
                ["kovak", "prepare-shaders"]
                    .into_iter()
                    .chain(args.iter().copied()),
            )
        };
        assert!(parse(&[]).is_ok());
        assert!(parse(&["--pipelines"]).is_ok());
        for mode in ["fast", "balanced", "full"] {
            assert!(parse(&["--prepare-mode", mode, "--jobs", "8"]).is_ok());
        }
        assert!(parse(&["--prepare-mode", "unknown"]).is_err());
        assert!(parse(&["--prepare-mode", "fast", "--pipelines"]).is_err());
    }

    #[test]
    fn unreadable_files_are_skipped_but_allocation_failure_stops_preparation() {
        use std::io::{Error, ErrorKind};

        let path = std::path::Path::new("large.rpf");
        assert!(!check_read(path, Err(Error::from(ErrorKind::PermissionDenied))).unwrap());
        assert!(check_read(path, Ok(())).unwrap());
        let err = check_read(path, Err(Error::from(ErrorKind::OutOfMemory))).unwrap_err();
        assert!(err.to_string().contains("large.rpf"));
        assert_eq!(
            err.downcast_ref::<Error>().unwrap().kind(),
            ErrorKind::OutOfMemory
        );
    }

    #[test]
    fn scan_stops_at_the_first_rejected_job_for_small_and_windowed_files() -> std::io::Result<()> {
        let nonce = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("kovak-stop-{}-{nonce}", std::process::id()));
        for offset in [0, (1 << 20) - 2] {
            let mut data = vec![0; offset];
            for id in 1..=2 {
                let mut shader = [0u8; 32];
                shader[..4].copy_from_slice(b"DXBC");
                shader[4] = id;
                shader[24] = 32;
                data.extend(shader);
            }
            std::fs::write(&path, data)?;
            let mut ids = Vec::new();
            let result = scan(
                std::slice::from_ref(&path),
                |bytes, _| {
                    ids.push(bytes[4]);
                    anyhow::bail!("queue closed")
                },
                |_, _| {},
            );
            std::fs::remove_file(&path)?;
            assert_eq!(result.unwrap_err().to_string(), "queue closed");
            assert_eq!(ids, [1]);
        }
        Ok(())
    }

    #[test]
    fn scan_submits_each_distinct_container_once() -> std::io::Result<()> {
        let nonce = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("kovak-scan-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&root)?;
        let mut shader = [0u8; 32];
        shader[..4].copy_from_slice(b"DXBC");
        shader[24] = 32;
        let first = root.join("first");
        let other = root.join("other");
        let copy = root.join("copy");
        std::fs::write(&first, shader)?;
        std::fs::write(&other, b"invalid DXBC")?;
        std::fs::write(&copy, [shader, shader].concat())?;

        let paths = [first.clone(), other.clone(), copy.clone()];
        let mut prepared = Vec::new();
        let (n, _, unreadable) = scan(
            &paths,
            |bytes, _| {
                prepared.push(bytes);
                Ok(())
            },
            |_, _| {},
        )
        .unwrap();
        assert_eq!(n, 1);
        assert_eq!(unreadable, 0);
        assert_eq!(prepared, [shader]);
        std::fs::remove_file(first)?;
        std::fs::remove_file(other)?;
        std::fs::remove_file(copy)?;
        std::fs::remove_dir(root)
    }

    #[test]
    fn scan_finds_packed_shaders_in_nested_files() -> std::io::Result<()> {
        let nonce = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let root =
            std::env::temp_dir().join(format!("kovak-packed-{}-{nonce}", std::process::id()));
        let dir = root.join("nested");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("archive");
        // A raw deflate stream containing a 32-byte DXBC header with no parts.
        let archive = b"SGD5\x00\x32\x17\0\0\0\xe7\xdc\x0d\0\x17\0\0\0\x20\0\0\0\x73\x89\x70\x72\x66\xc0\x02\x14\xa0\x34\x00";
        std::fs::write(&path, archive)?;
        let paths = [root.clone()];
        let mut prepared = Vec::new();
        assert_eq!(
            scan(
                &paths,
                |bytes, _| {
                    prepared.push(bytes);
                    Ok(())
                },
                |_, _| {}
            )
            .unwrap()
            .0,
            1
        );
        assert_eq!(prepared.len(), 1);
        assert_eq!(Container::parse(&prepared[0]).unwrap().size, 32);
        std::fs::remove_file(path)?;
        std::fs::remove_dir(dir)?;
        std::fs::remove_dir(root)
    }

    #[test]
    fn fast_pool_respects_cpu_and_absolute_limits() {
        assert_eq!(fast_prepare_workers(None, 64), 24);
        assert_eq!(fast_prepare_workers(Some(1000), 8), 8);
        assert_eq!(fast_prepare_workers(Some(0), 0), 1);
        assert_eq!(fast_prepare_workers(Some(3), 8), 3);
    }

    #[test]
    fn missing_scan_path_is_reported() {
        let dir = std::env::temp_dir().join(format!("kovak-missing-{}-{}", std::process::id(), std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()));
        let (count, _, unreadable) = scan(&[dir], |_, _| unreachable!(), |_, _| {}).unwrap();
        assert_eq!((count, unreadable), (0, 1));
    }

    #[test]
    fn empty_scan_ends_immediately() {
        let (count, _, unreadable) = scan(&[], |_, _| unreachable!(), |_, _| unreachable!()).unwrap();
        assert_eq!(count, 0);
        assert_eq!(unreadable, 0);
    }
}
