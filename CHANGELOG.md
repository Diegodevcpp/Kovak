# Changelog

## Unreleased

- Replaced buffer descriptor membership/change-set locks with bounded atomic bitmaps and a two-level dirty-word index. Retained the original locked backend behind KOVAK_OPT_BUFFER_INDEX=0, with randomized equivalence and concurrent drain checks.
- Removed common-case heap allocations when recording and replaying up to four enhanced-barrier groups; larger packets spill normally and preserve record bytes.

- Added CPU-aware Auto rendering threads (6 on up to 12 logical CPUs, 7 on 14, 8 on larger CPUs); saved manual choices remain explicit. Streaming and submission defaults now also protect 16-thread CPUs.
- Reworked GPU detile scratch into frame-sealed, VRAM-aware 16 MiB arenas with bounded growth, CPU fallback, off-lock idle retirement on subsequent streaming, and creation-failure recovery. Full 4K BC7 mips now fit.
- Added bounded retries for transient Windows settings/config/binding replacement locks, with concurrent-edit guards for settings and bindings.
- Added CPU/override, threaded arena-lifetime, Windows file-lock, and 4K GPU detile regression coverage. See docs/upstream-review.md for scope, attribution, and measurement limits.

## 1.2.0

- Integrated contributor fixes for paired-build rollback validation, persistent save-failure status, unreadable shader input and failed-pipeline summaries, bounded Fast preparation workers, post-exit log draining, translations, and regression coverage.
- Wake upload allocators when reusable heap space returns, including while another thread remains inside heap creation. Generation checks prevent lost notifications; pool checks and driver calls run outside the refill mutex.
- Batch pending texture-retirement credits by submission/frame, maintain exact running totals, and expire ordered prefixes instead of rescanning every texture each frame. Out-of-order timestamps use an exact filtering fallback.
- Replaced duplicate pipeline queue entries with keyed FIFO lanes, constant-time promotion/bumping via validated slot hints, and immediate removal after inline claims. Priority tiers and shader-conflict lookahead remain in effect.
- Added a bounded decoded-shader RAM cache with per-key load sharing, LRU eviction, failure retry, panic wakeups, and RAM/commit-pressure hysteresis. `KOVAK_SHADER_MEMORY_MB=0` disables it.
- Shared immutable DXIL directly during post-warmup pipeline reloads instead of rebuilding owned shader snapshots and copying the code again.
- Added randomized scheduler and LRU oracles, threaded invalidation/failure tests, disk-cache integration regressions, and CPU/I/O comparisons. The indexed queue trades additional metadata and cold CPU overhead for bounded unique references; see `docs/runtime-reuse.md`.
- Replaced the GPU buffer heap free-range trees with compact 64 KiB page bitmaps. Allocation and retirement update metadata in place, with identical fullest-heap and lowest-address placement decisions.
- Skip heaps that cannot improve the current allocation candidate, stop at an exact fill, and stop speculative upload-capacity scans once enough contiguous space is found.
- Added exhaustive and randomized allocator comparisons, a reproducible CPU benchmark, and an opt-in physical Radeon placed-buffer copy/lifetime test. CPU allocator timings do not establish gameplay FPS gains.

## 1.1.0

- Improved memory-pressure recovery: streaming may reach level 4 above the effective VRAM budget, empty fixed-tile heaps become reclaimable, and over-budget spares retire after one second.
- Limited small-card buffer-copy slab slack to 16 MiB, stopped growing local slabs under pressure, and moved replaced heap destruction outside the slab lock. Existing free slab space remains usable; shared-memory slabs keep their separate budget.
- Ported vodka-rdna's program-specific RDNA 2 non-uniform descriptor fix and included GPU generation in shader and warm-pipeline cache keys.
- Corrected RX 7600M XT classification and disabled the faulting glass prepass by default on RDNA 2. `KOVAK_AMD_GLASS_PREPASS` remains available for driver testing.
- These AMD paths have regression coverage; gameplay FPS gains have not been measured. See `docs/amd.md` for scope and attribution.
- Added opt-in runtime frame capture with bounded background writing and timed finalization.
- Added `kovak benchmark` validation, summaries, JSON/timeline/hitch exports, and quality-aware comparison/regression gates.
- Replaced duplicated shader dominator analysis with a shared hybrid bit-vector/semidominator engine.
- Replaced repeated irreducible-loop reachability searches with deterministic strongly connected components and register liveness sweeps with a predecessor worklist.
- Added bounded offline work leases, cancellation, draining, dynamic worker-limit wakeups, and fair priority for previously drawn shaders.
- Indexed in-flight shader keys during renderer pipeline lookahead.
- Added serialized-shader integrity digests and validated cache repair shared by independently opened cache handles.

## 1.0.0

- Removed embedded development-checkout paths from release behavior and remapped compiler paths and PDB references for portable builds.
- Removed leftover project branding from launcher diagnostics, translations, ultrawide options, and internal movie tags while preserving credits and legacy configuration support.
- Split runtime startup, CLI parsing, commands, and title patch registration into application modules.
- Added a shared configuration library with portable profiles, explicit environment precedence, and legacy variable aliases.
- Replaced native command mutation with inspectable launch plans and separate storage, graphics, input, and argument phases.
- Grouped native IPC adapters by feature and centralized settings-write and operation gates.
- Added typed desktop/native contracts and a bounded console model.
- Coalesced concurrent conversion-cache misses and preserved existing cache keys and artifacts.
- Reimplemented renderer descriptor allocation with a hierarchical availability index and bit-parallel contiguous-run search, with compatibility tests and a CPU benchmark.
- Restored source attribution and extended configuration, CLI, desktop, and packaging regression coverage.

## 0.8.0

- Organized source into engine components, desktop integration, runtime commands and patches, shader resources, and vendor dependencies.
- Unified runtime crates, modules, environment variables, settings keys, and diagnostics under the Kovak name.
- Rebuilt the portable Windows package with matching, commit-stamped runtime and launcher binaries.
- Applied the silver K and lime orbit branding to the launcher, Windows icon, favicon, and repository header.
- Matched the default Kovak palette to the logo's lime accent and charcoal background.
- Renamed the launcher, runtime, installer, and portable package to Project Kovak.
- Simplified navigation and quick settings, with machine details available on demand.
- Grouped frontend code into views, components, configuration, runtime helpers, and styles.
- Preserved saved settings and migration support for existing installations.
- Disabled in-app updates until a release source is configured.
- Fixed Kovak build-stamp validation and Windows test fixtures.
- Replaced old project labels in save import and removed the previous release shortcut.

## 0.7.0

Initial Project Kovak source tree.
