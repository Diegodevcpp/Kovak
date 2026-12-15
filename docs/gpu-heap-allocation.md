# GPU buffer heap allocation

The changes after v1.1.0 replace the renderer's offset-ordered free-range trees with a fixed-page bitmap. They apply to upload, readback, shared-memory, ordinary GPU-buffer, and fixed-tile ray-tracing heaps. Texture heaps managed by D3D12MA are outside this change.

## Runtime behavior

Each allocation already occupied a whole number of 64 KiB pages. The bitmap records one free bit per page: 128 bytes for a 64 MiB heap, 256 bytes for a 128 MiB heap, and 8 bytes for a 4 MiB fixed-tile heap, plus the small map header. Splitting and joining free space now update the existing bitmap without allocating or releasing tree nodes. The bitmap itself is allocated once while creating a heap, outside the pool lock.

The search retains the previous policy: choose the fitting heap with the least total free space, keep the first heap on equal free-space counts, and use the lowest fitting offset within it. Word operations locate runs within a 64-page word and carry free suffixes across word boundaries for larger requests. A normal heap has at most 32 words to examine.

Heap selection skips maps with insufficient total free pages and maps that cannot improve the current candidate. An exact fill ends the search. Upload refill checks stop after finding two complete 32 MiB chunks; fragmented holes count only when they form a sufficiently large contiguous run.

The pool mutex still protects selection, reservation, and return. Range changes validate the complete interval before changing any bits. Invalid overlaps, duplicate returns, overflow, and out-of-bounds ranges leave metadata untouched. The production integration asserts those internal invariants.

Buffer destruction still returns its pages through the buffer's private COM object. The last reference must disappear before pages become reusable. GPU fence completion, heap sizes, growth gates, memory-pressure limits, resource state transitions, and committed-resource fallback follow the existing paths.

## Verification

The CPU tests check all 65,536 fragmentation patterns of a 16-page map, runs crossing word boundaries, partially occupied final words, rejected changes, stable heap selection, and 120,000 allocation/retirement operations against a boolean-page oracle. They also compare contiguous refill capacity with an independent run calculation.

The standalone benchmark compares the original tree algorithm with the production bitmap implementation. Every allocation decision in each trace must match before timings are reported. It includes construction, allocation, retirement, and trace-output collection; it excludes D3D12 resource creation and measures no GPU or game frame time. Each workload has 30,000 operations, one warmup, and seven measured runs; the reported time is the median. Fixed-tile churn uses 4 MiB heaps rather than the normal 128 MiB heaps.

```powershell
rustc -O --edition 2024 engine/renderer/benches/page_runs.rs -o target/page-runs-bench.exe
.\target\page-runs-bench.exe
```

Example local Windows x64 results with rustc 1.98.1, after the build processes finished:

| Workload | Tree metadata | Bitmap metadata |
| --- | ---: | ---: |
| Single heap | 2.233 ms | 0.689 ms |
| Small buffers | 3.894 ms | 0.892 ms |
| Mixed streaming sizes | 4.068 ms | 3.728 ms |
| Fragmented misses | 199.656 ms | 14.675 ms |
| Fixed-tile churn | 3.711 ms | 0.823 ms |

These measurements include the heap-selection shortcut as well as the bitmap implementation. The miss-heavy case deliberately stresses fragmentation; it does not represent a typical game frame. Repeat the harness on the intended CPU before generalizing these results.

For hardware validation on a Radeon supporting the runtime's D3D12 requirements:

```powershell
cargo test --locked --lib -p kovak-gpu heaps::hardware::amd_placed_buffers_copy_and_recycle_after_last_reference -- --ignored --exact --nocapture
```

The hardware test creates real placed upload and readback buffers through the production allocator, copies known data on a GPU copy queue, waits for its fence, and compares every returned word. It repeats with different sizes and verifies that dropping one COM reference does not return pages while another reference remains. Run it alone so unrelated GPU work cannot change the pool accounting under test.

Local validation passed 585 renderer tests, 60 runtime/CLI tests, the runtime build, and the hardware test's 64 copies on an RX 6600. The default suites left 21 opt-in tests ignored; the placed-buffer hardware test was run separately. This change has not been gameplay-benchmarked.

Synthetic allocator improvements do not establish lower gameplay frame times or an FPS increase. Validate those separately with the [frame-capture tools](benchmarking.md) under a repeatable scene and cache state.
