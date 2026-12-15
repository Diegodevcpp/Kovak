# Runtime core changes after v1.0.0

This work changes shader compilation, offline scheduling, and disk-cache behavior. It retains the engine's source credits and does not claim independent authorship of the remaining renderer or translation rules.

## Shader graph analysis

`engine/translation/src/control_flow.rs` provides compact forward and reverse adjacency lists, successor-order reverse postorder, immediate dominators, induced strongly connected components, and backward bit-vector liveness. IR construction, DXIL optimization, loop shaping, and wave lane pairing call this implementation.

For up to 64 blocks, dominators use one machine-word set per block. Larger graphs use Lengauer-Tarjan semidominators and iterative path compression. Unreachable nodes retain `usize::MAX`, and a graph's root dominates itself. Traversals and union-find compression use explicit stacks.

Irreducible-loop discovery now finds strongly connected components once per induced region, then removes a single-entry header when searching nested loops. Component and member ordering preserve the previous choice of a region to split. This replaces repeated forward and backward reachability searches from individual blocks. The node-splitting policy and generated instructions remain the existing policy.

Register liveness uses compact fixed-point sweeps for tiny programs, one reverse-topological sweep for larger acyclic programs, and a predecessor worklist for larger cyclic programs. The worklist schedules predecessors only after their successor's input set changes. Queue membership is tracked separately to avoid duplicate work at joins. Definitions, uses, bit widths, unreachable blocks, and returned live-in/live-out sets retain their previous meaning.

The graph source is included in `kovak_shader::sources()`, so changes invalidate cached translations. Existing translation cache rules and host settings still participate in the key.

## Offline preparation

`kovak_pipeline::execution::WorkQueue` owns pending jobs and their byte costs. Both a byte budget and a job-count budget bound outstanding work, including jobs currently held by workers. One oversized job is admitted when no other job is outstanding so discovery can progress without raising its general memory limit.

Taking a job returns a lease. Dropping the lease releases its allocation, byte budget, and active-worker slot. A panicking worker cancels unstarted work and wakes blocked discovery. EOF closes the producer and drains pending jobs; cancellation prevents new delivery. Job destruction occurs outside the queue lock.

Previously drawn shaders receive interactive priority in Balanced mode, with at most eight interactive jobs before a waiting normal job. FIFO order is retained inside each lane. External concurrency limits are sampled after notifications and on a bounded timeout so increasing a limit does not require another job to finish first. Diagnostic counters track outstanding and peak work without changing launcher progress messages.

## Renderer pipeline lookahead

The renderer keeps the existing pipeline priority lanes, scan limit, first-use stage flags, and fallback selection. Shader keys being compiled now have a counted membership index. Scheduling a candidate tests each shader key against this index instead of scanning all active worker claims. Releasing one worker decrements only its claims; shared keys and quad-pixel keys remain distinct.

## Shader cache integrity and repair

Serialized shaders carry a BLAKE3 digest covering metadata and DXIL bytes. The converter version and encoding marker change, so earlier cache entries are left unused under their previous keys. A failed integrity or structure check causes a repair.

`Cache::read_or_convert` decodes a cached entry optimistically. On a miss or invalid artifact, it acquires the per-key job gate and reads again before translating. Independently opened cache handles in the same process share these gates by canonical directory. This prevents one reader deleting the artifact another reader just repaired.

New output must validate before the previous bad entry is retired. Temporary files are owned and removed on failure or unwinding; leftover names from a previous process do not immediately fail a new write. Publication uses a complete staged file and rename. The gates are process-local: separate processes can still duplicate conversion work, and this change does not promise a cross-process transaction or crash durability across power loss.

## Verification and limits

Tests compare dominators against vertex removal, components against mutual reachability, loop selection against the previous implementation, and liveness against full fixed-point sweeps. They cover duplicate edges, nonzero roots, unreachable blocks, all directed graphs through four nodes, randomized larger graphs, and a 100,000-node chain. Existing shader semantics and DXIL tests remain enabled.

Queue tests cover bounded memory and job counts, priority fairness, draining, cancellation, panics, oversized jobs, and external throttle changes. Cache tests cover concurrent repair through independently opened handles, rejected converter output, failed publication cleanup, and preservation of an old entry when conversion fails. Shader-encoding tests mutate and truncate serialized artifacts.

The CPU-only graph benchmark includes adjacency construction for the replacement and checks dominator/liveness equality before timing. Compile it with:

```powershell
rustc -O --edition 2024 engine/translation/benches/control_flow.rs -o target/control-flow-bench.exe
.\target\control-flow-bench.exe
```

Synthetic graph analysis timing does not measure game FPS. Small liveness graphs may spend more time on graph/queue setup than the previous sweep, while larger cyclic cases benefit from selective propagation. GPU output, game compatibility, and frame-time effects still require real title captures on supported hardware.

An example Windows x64 run on a Ryzen 5 3600 with rustc 1.98.1 (`-O`, one warmup, median of seven samples) measured the following. Timings include graph construction; the pipeline benchmark isolates membership checks across 256 candidates and excludes driver compilation. The harnesses check equivalent results before reporting timings.

| Synthetic workload | Previous | Current |
| --- | ---: | ---: |
| Dominators, 2,048-block diamond graph | 212.43 µs | 131.45 µs |
| Liveness, 2,048-block crossed loops | 408.61 µs | 72.91 µs |
| Liveness, 16-block chain | 0.98 µs | 1.70 µs |
| Pipeline membership, 64 workers | 25.10 µs | 4.00 µs |
| Pipeline membership, 4 workers | 3.99 µs | 5.03 µs |

These results show both improvements and regressions; they do not establish an overall compile-time or frame-time speedup for a game. Repeat both benchmarks on the intended hardware and validate representative shader captures before making that claim. Pipeline lookahead has a separate CPU-only harness at `engine/renderer/benches/pipeline_lookahead.rs`.
