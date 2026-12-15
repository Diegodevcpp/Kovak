use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};

use crate::Converter;

/// Identifies one conversion result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CacheKey(blake3::Hash);

impl CacheKey {
    pub fn new(converter: &dyn Converter, input: &[u8]) -> Self {
        let mut h = blake3::Hasher::new();
        h.update(converter.id().as_bytes());
        h.update(&[0]);
        h.update(&converter.version().to_le_bytes());
        h.update(input);
        CacheKey(h.finalize())
    }

    pub fn to_hex(&self) -> String {
        self.0.to_hex().to_string()
    }
}

/// Content-addressed store under the user's cache directory.
#[derive(Debug, Clone)]
pub struct Cache {
    root: PathBuf,
    jobs: Arc<crate::jobs::Jobs>,
}

/// Conversion outcome used by callers that report cache work separately from
/// newly produced output. A waiter for another worker's result is a cache hit.
#[derive(Debug, Clone)]
pub struct Conversion {
    pub key: CacheKey,
    pub path: PathBuf,
    pub cached: bool,
}

impl Cache {
    /// Opens (creating) a cache at `root`. Refuses locations inside the repo.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        kovak_core::ensure_outside_repo(&root)?;
        std::fs::create_dir_all(&root).with_context(|| format!("creating {}", root.display()))?;
        let jobs = crate::jobs::shared(&std::fs::canonicalize(&root)?);
        Ok(Cache { root, jobs })
    }

    pub fn path_for(&self, key: &CacheKey) -> PathBuf {
        let hex = key.to_hex();
        self.root.join(&hex[..2]).join(&hex[2..])
    }

    /// Returns the cached output for `input`, converting it first if needed.
    pub fn get_or_convert(&self, converter: &dyn Converter, input: &[u8]) -> Result<PathBuf> {
        self.convert(converter, input).map(|result| result.path)
    }

    pub fn convert(&self, converter: &dyn Converter, input: &[u8]) -> Result<Conversion> {
        let looking = kovak_tracy::zone!("cache: look up");
        let key = CacheKey::new(converter, input);
        let path = self.path_for(&key);
        let found = path.is_file();
        drop(looking);
        if found {
            tracing::trace!(converter = converter.id(), key = %key.to_hex(), "cache: hit");
            return Ok(Conversion {
                key,
                path,
                cached: true,
            });
        }
        let job = self.jobs.acquire(key);
        let _owner = job.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if path.is_file() {
            return Ok(Conversion {
                key,
                path,
                cached: true,
            });
        }
        let output = converter
            .convert(input)
            .with_context(|| format!("converter {} v{}", converter.id(), converter.version()))?;
        let _zone = kovak_tracy::zone!("cache: write");
        let dir = path.parent().expect("hashed path has a parent");
        std::fs::create_dir_all(dir)?;
        // Write-then-rename so readers never see partial output.
        Temporary::create(dir)?.publish(&path, &output, false)?;
        Ok(Conversion {
            key,
            path,
            cached: false,
        })
    }

    /// Read and validate cached bytes before returning a typed result. Invalid
    /// entries are checked again under the per-key gate, so concurrent readers
    /// cannot delete a replacement another reader has just repaired.
    pub fn read_or_convert<T>(
        &self,
        converter: &dyn Converter,
        input: &[u8],
        decode: impl Fn(&[u8]) -> Option<T>,
    ) -> Result<(T, Conversion)> {
        let key = CacheKey::new(converter, input);
        let path = self.path_for(&key);
        let read = || -> Result<Option<T>> {
            match std::fs::read(&path) {
                Ok(bytes) => Ok(decode(&bytes)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
            }
        };
        if let Some(value) = read()? {
            return Ok((
                value,
                Conversion {
                    key,
                    path,
                    cached: true,
                },
            ));
        }
        let gate = self.jobs.acquire(key);
        let _owner = gate.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(value) = read()? {
            return Ok((
                value,
                Conversion {
                    key,
                    path,
                    cached: true,
                },
            ));
        }
        let output = converter
            .convert(input)
            .with_context(|| format!("converter {} v{}", converter.id(), converter.version()))?;
        let value = decode(&output).context("converter produced an invalid cache artifact")?;
        let dir = path.parent().expect("hashed path has a parent");
        std::fs::create_dir_all(dir)?;
        // Stage and validate the complete replacement before retiring a bad entry.
        Temporary::create(dir)?.publish(&path, &output, true)?;
        Ok((
            value,
            Conversion {
                key,
                path,
                cached: false,
            },
        ))
    }
}

struct Temporary {
    path: PathBuf,
    file: Option<std::fs::File>,
}
impl Temporary {
    fn create(dir: &Path) -> Result<Self> {
        for _ in 0..128 {
            let path = tempfile_in(dir);
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(file) => {
                    return Ok(Self {
                        path,
                        file: Some(file),
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
        anyhow::bail!("cannot allocate a temporary cache artifact")
    }

    fn publish(mut self, path: &Path, output: &[u8], replace_invalid: bool) -> Result<()> {
        self.file.as_mut().unwrap().write_all(output)?;
        drop(self.file.take());
        if replace_invalid {
            match std::fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        std::fs::rename(&self.path, path).or_else(|error| {
            if !replace_invalid && path.is_file() {
                Ok(())
            } else {
                Err(error)
            }
        })?;
        Ok(())
    }
}
impl Drop for Temporary {
    fn drop(&mut self) {
        drop(self.file.take());
        let _ = std::fs::remove_file(&self.path);
    }
}

fn tempfile_in(dir: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(".tmp-{}-{n}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::{Cache, CacheKey};
    use crate::Converter;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Reverses its input, counting the runs; fails on an empty input.
    struct Reverse {
        id: &'static str,
        version: u32,
        runs: AtomicUsize,
    }

    impl Reverse {
        fn new(id: &'static str, version: u32) -> Self {
            Reverse {
                id,
                version,
                runs: AtomicUsize::new(0),
            }
        }

        fn runs(&self) -> usize {
            self.runs.load(Ordering::Relaxed)
        }
    }

    impl Converter for Reverse {
        fn id(&self) -> &'static str {
            self.id
        }

        fn version(&self) -> u32 {
            self.version
        }

        fn convert(&self, input: &[u8]) -> anyhow::Result<Vec<u8>> {
            self.runs.fetch_add(1, Ordering::Relaxed);
            anyhow::ensure!(!input.is_empty(), "nothing to reverse");
            Ok(input.iter().rev().copied().collect())
        }
    }

    /// A fresh cache root outside the source tree, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("kovak-cache-{name}-{}", std::process::id()));
            std::fs::create_dir(&dir).unwrap();
            Scratch(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Every file below `dir`, relative to it.
    fn files(dir: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut pending = vec![dir.to_path_buf()];
        while let Some(next) = pending.pop() {
            for entry in std::fs::read_dir(&next).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    found.push(path.strip_prefix(dir).unwrap().to_path_buf());
                }
            }
        }
        found
    }

    #[test]
    fn the_key_depends_on_the_converter_its_version_and_the_input() {
        let key = CacheKey::new(&Reverse::new("a", 1), b"input");
        assert_eq!(key, CacheKey::new(&Reverse::new("a", 1), b"input"));
        assert_ne!(key, CacheKey::new(&Reverse::new("b", 1), b"input"));
        assert_ne!(key, CacheKey::new(&Reverse::new("a", 2), b"input"));
        assert_ne!(key, CacheKey::new(&Reverse::new("a", 1), b"inpu"));
        // The id ends where the input begins.
        assert_ne!(
            CacheKey::new(&Reverse::new("ab", 1), b""),
            CacheKey::new(&Reverse::new("a", 1), b"b")
        );
        assert_eq!(key.to_hex().len(), 64);
    }

    #[test]
    fn an_output_is_stored_under_its_key_and_converted_once() {
        let scratch = Scratch::new("once");
        let cache = Cache::open(&scratch.0).unwrap();
        let reverse = Reverse::new("reverse", 1);

        let path = cache.get_or_convert(&reverse, b"abc").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"cba");
        let hex = CacheKey::new(&reverse, b"abc").to_hex();
        assert_eq!(path, scratch.0.join(&hex[..2]).join(&hex[2..]));
        assert_eq!(path, cache.path_for(&CacheKey::new(&reverse, b"abc")));

        assert_eq!(cache.get_or_convert(&reverse, b"abc").unwrap(), path);
        assert_eq!(reverse.runs(), 1, "the second call is a hit");

        let other = cache.get_or_convert(&reverse, b"abd").unwrap();
        assert_ne!(other, path);
        assert_eq!(std::fs::read(&other).unwrap(), b"dba");
        // A new version converts again and leaves the old output alone.
        let newer = Reverse::new("reverse", 2);
        assert_ne!(cache.get_or_convert(&newer, b"abc").unwrap(), path);
        assert_eq!(newer.runs(), 1);
        assert_eq!(
            files(&scratch.0).len(),
            3,
            "outputs only, no temporary files"
        );
    }

    #[test]
    fn a_failed_conversion_stores_nothing_and_is_tried_again() {
        let scratch = Scratch::new("failed");
        let cache = Cache::open(&scratch.0).unwrap();
        let reverse = Reverse::new("reverse", 7);

        let error = cache.get_or_convert(&reverse, b"").unwrap_err();
        assert_eq!(
            format!("{error:#}"),
            "converter reverse v7: nothing to reverse"
        );
        assert!(cache.get_or_convert(&reverse, b"").is_err());
        assert_eq!(reverse.runs(), 2);
        assert_eq!(files(&scratch.0), Vec::<PathBuf>::new());
    }

    #[test]
    fn an_empty_output_is_a_hit_too() {
        struct Nothing(AtomicUsize);
        impl Converter for Nothing {
            fn id(&self) -> &'static str {
                "nothing"
            }
            fn version(&self) -> u32 {
                0
            }
            fn convert(&self, _: &[u8]) -> anyhow::Result<Vec<u8>> {
                self.0.fetch_add(1, Ordering::Relaxed);
                Ok(Vec::new())
            }
        }
        let scratch = Scratch::new("empty");
        let cache = Cache::open(&scratch.0).unwrap();
        let nothing = Nothing(AtomicUsize::new(0));
        let path = cache.get_or_convert(&nothing, b"x").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"");
        assert_eq!(cache.get_or_convert(&nothing, b"x").unwrap(), path);
        assert_eq!(nothing.0.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn threads_converting_the_same_input_all_get_the_whole_output() {
        let scratch = Scratch::new("threads");
        let cache = Cache::open(&scratch.0).unwrap();
        let reverse = Reverse::new("reverse", 1);
        let input: Vec<_> = (0..=255u8).cycle().take(1 << 16).collect();
        let expected: Vec<_> = input.iter().rev().copied().collect();
        let start = std::sync::Barrier::new(8);

        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    start.wait();
                    let path = cache.get_or_convert(&reverse, &input).unwrap();
                    assert_eq!(std::fs::read(path).unwrap(), expected);
                });
            }
        });
        assert_eq!(files(&scratch.0).len(), 1);
        assert_eq!(
            reverse.runs(),
            1,
            "concurrent misses must share one conversion"
        );
    }

    #[test]
    fn cloned_handles_report_reused_results_without_running_the_converter() {
        let scratch = Scratch::new("clones");
        let cache = Cache::open(&scratch.0).unwrap();
        let reverse = Reverse::new("reverse", 1);
        let first = cache.convert(&reverse, b"sample").unwrap();
        let reused = cache.clone().convert(&reverse, b"sample").unwrap();
        assert!(!first.cached);
        assert!(reused.cached);
        assert_eq!(first.key, reused.key);
        assert_eq!(first.path, reused.path);
        assert_eq!(reverse.runs(), 1);
    }

    #[test]
    fn a_cache_inside_the_source_tree_is_refused_and_not_created() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("kovak-cache-test-refused");
        assert!(Cache::open(&root).is_err());
        assert!(!root.exists());
    }

    #[test]
    fn invalid_entries_are_repaired_once_across_independent_handles() {
        let scratch = Scratch::new("repair");
        let cache = Cache::open(&scratch.0).unwrap();
        let reverse = Reverse::new("checked", 1);
        let path = cache.get_or_convert(&reverse, b"abc").unwrap();
        std::fs::write(&path, b"torn artifact").unwrap();
        let handles: Vec<_> = (0..8).map(|_| Cache::open(&scratch.0).unwrap()).collect();
        let start = std::sync::Barrier::new(handles.len());
        std::thread::scope(|scope| {
            for handle in &handles {
                scope.spawn(|| {
                    start.wait();
                    let (value, result) = handle
                        .read_or_convert(&reverse, b"abc", |bytes| {
                            (bytes == b"cba").then(|| bytes.to_vec())
                        })
                        .unwrap();
                    assert_eq!(value, b"cba");
                    assert_eq!(std::fs::read(result.path).unwrap(), b"cba");
                });
            }
        });
        assert_eq!(
            reverse.runs(),
            2,
            "one original conversion and one shared repair"
        );
        assert_eq!(files(&scratch.0).len(), 1);
        let (_, result) = cache
            .read_or_convert(&reverse, b"abc", |bytes| (bytes == b"cba").then_some(()))
            .unwrap();
        assert!(result.cached);
    }

    #[test]
    fn rejecting_new_output_leaves_the_previous_artifact_and_no_temporary_file() {
        let scratch = Scratch::new("reject-output");
        let cache = Cache::open(&scratch.0).unwrap();
        let reverse = Reverse::new("checked", 1);
        let path = cache.get_or_convert(&reverse, b"abc").unwrap();
        std::fs::write(&path, b"old broken data").unwrap();
        assert!(
            cache
                .read_or_convert(&reverse, b"abc", |_| None::<()>)
                .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"old broken data");
        assert_eq!(files(&scratch.0).len(), 1);
    }

    #[test]
    fn a_failed_publication_always_cleans_its_temporary_file() {
        let scratch = Scratch::new("publish-failed");
        let cache = Cache::open(&scratch.0).unwrap();
        let reverse = Reverse::new("checked", 1);
        let path = cache.path_for(&CacheKey::new(&reverse, b"abc"));
        std::fs::create_dir_all(&path).unwrap();
        let temporary = super::Temporary::create(path.parent().unwrap()).unwrap();
        let staged = temporary.path.clone();
        assert!(temporary.publish(&path, b"cba", true).is_err());
        assert!(!staged.exists());
        assert!(path.is_dir());
    }

    #[test]
    fn converter_failure_never_retires_the_original_invalid_entry() {
        let scratch = Scratch::new("failed-repair");
        let cache = Cache::open(&scratch.0).unwrap();
        let reverse = Reverse::new("checked", 1);
        let path = cache.path_for(&CacheKey::new(&reverse, b""));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"old").unwrap();
        assert!(
            cache
                .read_or_convert(&reverse, b"", |_| None::<()>)
                .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        assert_eq!(files(&scratch.0).len(), 1);
    }
}
