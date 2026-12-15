# Pipeline scheduling and shader reuse

These changes after v1.1.0 affect scheduling metadata and CPU-side shader reuse. They retain the existing six priority lanes, shader-conflict lookahead, disk integrity checks, and upstream credits. They do not establish a gameplay FPS increase.

## Unique pipeline work

The scheduler now stores a pipeline once in an indexed set of linked FIFO lanes. The identity is the live `Pending` object's pointer, not its display name or shader hash. Pipelines with the same display name remain independent. The queue owns a strong reference, so the pointer cannot be reused while its entry is live.

Promoting a preload to requested work moves its existing slot. Bumping requested work moves the same slot to the front. An inline title-thread claim removes the queued reference immediately. These paths no longer leave old entries behind to be skipped by a future worker. A reused slot validates its key before accepting a cached position hint.

Workers retain their existing order: requested, compute, previously drawn graphics, depth-only shadows, other non-depth graphics, then geometry. Graphics still inspect at most 256 entries for first-use shader conflicts and fall back to the front when every inspected candidate conflicts. Removing a selected entry unlinks its slot rather than shifting the intervening entries.

The slots and key index retain capacity for reuse. This bounds nodes by peak unique queued work, rather than the number of bumps, but consumes more metadata per unique entry than a plain deque. This is a storage and lifecycle change with a CPU tradeoff, not an unconditional scheduler speedup.

## Decoded shader results

The existing content-addressed disk cache still validates translations and repairs bad artifacts. An additional in-memory LRU retains nearby results under the same complete conversion key: translator build, converter ID/version, host wave mode, relevant diagnostics, effective translation rules, screen-effect strips, and input bytes.

The default retained payload budget is 16 MiB, with at most 512 entries and 64 active coordination records. `KOVAK_SHADER_MEMORY_MB=0` disables retention and coordination; positive values are capped at 256 MiB. This is a local runtime setting and does not change shader output or require a separate shader translation key. Set it in `kovak.env` or the process environment before launch.

Payload accounting includes allocated metadata-vector capacity and the immutable DXIL allocation. Entry and flight counts separately bound bookkeeping. An oversized result is delivered but not retained, and does not evict smaller hot entries. Readers can keep an evicted result alive until they finish, so these are bounds on the cache's retained references, not on all active pipeline memory.

The cache samples physical RAM and commit headroom at most once a second, using a nonblocking coordination check. Retention pauses below the greater of 256 MiB or four times the configured payload budget. It resumes only after a further 256 MiB of headroom is available. Unknown figures preserve the previous state. Explicitly disabled retention stays disabled.

Concurrent misses for one key share a loader, including verified disk reads and decoding. Different keys load independently. Excess distinct misses bypass the coordination map instead of growing it indefinitely. Errors reach current waiters but are not negative-cached. A panicking loader wakes waiters before resuming its unwind; subsequent calls can retry.

Clearing or disabling retention detaches old loads from the current cache epoch. Their existing waiters still receive the result, but an old completion cannot erase a newer flight or populate the new epoch. Evicted values and detached maps are destroyed outside the cache mutex.

## Shared DXIL reloads

The retained result owns one immutable `Arc<[u8]>` for its code, plus binding metadata. Normal translation callers receive independent owned snapshots as before. The pipeline's post-warmup reload path borrows the immutable code directly. Repeated hot reloads therefore avoid reconstructing a full `HostShader`, copying its DXIL vector, and converting that copy into another Arc allocation.

The disk remains the fallback after eviction, disablement, or process exit. An externally deleted or damaged file may remain unnoticed while a valid in-memory result serves that key; on a memory miss the existing validation and repair path runs. Memory hits never introduce unvalidated disk bytes.

## Reproducing the checks

Run `scripts/check.ps1` for the runtime and launcher suites. Additional tests cover linked-lane invariants, 100,000 randomized queue operations against independent deques, stale position hints, FIFO priority, inline claims, cold/hot/quad cache separation, caller mutation, disk repair, shared-code lifetimes, and memory pressure recovery.

The memo tests coordinate real threads to cover same-key joining, different-key parallelism, errors, panics, recursive calls, clearing during a load, dynamic limits, and eviction outside the map lock. A separate randomized LRU comparison verifies payload totals and eviction order.

The CPU/I/O harness is independent of the game and generates its own input outside the repository:

```powershell
rustc -O --edition 2024 engine/pipelines/benches/runtime_reuse.rs -o target/runtime-reuse-bench.exe
.\target\runtime-reuse-bench.exe
```

It checks queue output equivalence before timing. The queue case includes cold metadata construction, promotion, repeated bumps, and drain. The I/O case compares 100 warm-OS-cache reads of a generated 256 KiB file plus a checksum against memory hits; it includes an owned payload copy, even though the new pipeline reload path can share the Arc directly. The checksum is a simple stand-in, not a shader translation benchmark.

The final local comparison, after build processes finished, recorded 113,334 retained deque references versus 10,000 unique queue entries. It showed slower cold queue construction/drain (1.237 ms versus 2.522 ms), while 100 repeated validated reads fell from 7.242 ms to 0.522 ms including an owned copy. The shared-result path took 0.006 ms for those 100 calls; that measures coordination overhead without a payload copy, not game frame time. These synthetic cases show both benefits and costs. Measure gameplay separately with the frame-capture tools before making frame-time claims.

## Upload refill and texture retirement

An upload allocator waiting for heap growth now rechecks reusable space when another buffer returns its pages. This can satisfy the request while the original creator remains inside a slow driver call. The creator retains exclusive growth ownership; a waiter never starts another heap for that event. A generation counter closes the gap between the final pool check and condvar sleep. Pool checks, COM reference operations, and heap creation execute outside the refill mutex. The existing deadline, recursive-creator fallback, and hard refusals remain in effect. Returns notify after the pool lock has been released.

Threaded tests hold the creator's permit while returning space, verify that one and multiple waiters complete, and force a notification into the final-check/sleep gap. Other tests cover spurious notifications, creator panics, timeout rechecks, and checking the pool without holding the gate mutex. An uncontended upload return now has an additional small mutex/notification cost; the benefit targets waiting behind heap growth.

Texture free-space credits now combine adjacent drops with the same submission/frame stamps and keep an exact running byte total. Ordered stamps expire from the front rather than scanning every retained texture record each frame. Both GPU completion and the frame grace must still be satisfied. If stamps arrive out of order, filtering preserves the exact eligibility predicate and returns to prefix expiration once the remaining records are ordered. Wide accounting prevents byte-total wrap, and checked frame subtraction avoids overflowing the grace-period calculation.

This changes accounting for pending retirement, not actual resource release or GPU fence ownership. The host still controls the lifetime of every texture and heap. Tests compare 100,000 ordered/disordered events against independent records, including frame resets, partially completed submissions, zero-byte drops, and large totals.

The standalone accounting comparison checks equal credits at every frame:

```powershell
rustc -O --edition 2024 engine/renderer/benches/mip_retirement.rs -o target/mip-retirement-bench.exe
.\target\mip-retirement-bench.exe
```

Final local CPU timings across 1,000 synthetic frames were 0.666 ms to 0.142 ms at 64 drops/frame, 12.594 ms to 3.050 ms at 1,024 drops/frame, and 1.683 ms to 0.755 ms for a disordered 64-drop stream. They exclude GPU execution and do not establish gameplay FPS gains.

## Buffer descriptor metadata and barrier packet storage

Buffer-view membership is now a bounded atomic bitmap instead of a mutex-protected BTreeSet. Changed slots use a second bitmap with one summary bit per dirty leaf word, replacing the mutex-protected HashSet. Membership lookup is constant time; sparse drains inspect summary words and selected leaves instead of locking, hashing, allocating and dropping set storage. Bitmap storage has a fixed ceiling of two bits per title slot plus one summary bit per 64 slots (32,000+256 bytes for 128,000 slots).

Each producer publishes a leaf bit before its summary bit with release ordering. A drain takes summary and leaf words with atomic exchanges. A racing event is consumed in the current pass or leaves its summary for the next pass; a late summary may cause one harmless empty scan. Removing a buffer invalidates its old slot; freeing a title slot reports an event without removing membership, matching the existing lifetime policy. Repeated writes coalesce. Snapshots are ordered by slot and observe individual atomic words while producers run; all quiescent results match the old sets. HostHeap's descriptor creation guards, ready-key publication, kept resources, range resolution and GPU fences are unchanged.

Set KOVAK_OPT_BUFFER_INDEX=0 to use the original locked backend for comparison. This metadata-only switch is excluded from the warm pipeline manifest identity and does not alter title shaders or PSO descriptions. Unit tests compare 320,000 randomized operations against the old backend, cover 64/4096-slot boundaries and partial final words, force summary/leaf drain races, and check concurrent producers with a draining consumer.

Deferred enhanced-barrier packets now keep up to four group headers, payload references and replay headers inline. Larger packets use ordinary heap storage. Retained resource references, record lengths, command ordering and fallback barriers remain the same. The record-byte test covers zero through 256 groups, including the inline/spill boundary.

Reproduce the metadata-only comparison (no D3D12 or game required):

    rustc -O --edition 2024 engine/renderer/benches/buffer_index.rs -o target/buffer-index-bench.exe
    .\target\buffer-index-bench.exe

The test alternates the two production backends, discards the first sample and reports medians of five samples. Both backends must produce identical checksums. Local results were:

| Workload | Locked (ms) | Atomic (ms) |
| --- | ---: | ---: |
| 1,000,000 empty change drains | 14.208 | 16.443 |
| 1,000,000 membership lookups | 65.511 | 2.382 |
| 300,000 updates with periodic drains | 49.775 | 7.171 |
| 1,000 sparse update/drain frames | 2.080 | 0.599 |
| 128 full membership snapshots | 8.949 | 4.998 |
| Eight writers, 80,000 updates each | 294.515 | 4.817 |

The empty case is about 2.2 ns slower per call locally because it reads the summary array; it skips atomic exchanges for empty summary words. This is a measured tradeoff, not a claim that every input is faster.

These are CPU metadata timings against Kovak's previous backend, not full frame timings or an upstream gameplay comparison. The comparison leaves rendering quality and GPU work unchanged; it does not establish a higher FPS than another project.

Final validation for this batch passed the full runtime/CLI checks (including 635 renderer tests), the normal runtime build, the 64-round physical Radeon copy/lifetime test, and the source privacy scan. No game was launched.
