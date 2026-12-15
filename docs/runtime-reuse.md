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
