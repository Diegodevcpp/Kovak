# Dynamic descriptor allocation

The renderer allocates temporary D3D12 descriptor slots while recording command lists and returns them after their resources can be retired. This implementation replaces the previous linear word search in `descriptor/host.rs`; it preserves the surrounding resource ownership and synchronization.

## Implementation

`engine/renderer/src/descriptor/slots.rs` owns a packed bitmap: a set bit means an allocated or reserved slot. Padding bits past the end are permanently allocated.

An availability hierarchy stores one bit per bitmap word that has a free slot. Each higher level identifies nonempty words in the level below. Single-slot searches follow this index instead of scanning occupied words. A 131,072-slot heap needs 16 KiB for its bitmap and 264 bytes for the hierarchy's bit arrays.

Contiguous requests first try the allocation cursor. Searches combine adjacent words' free suffixes and prefixes; within a word, repeated shift-and-intersect operations identify all valid starting positions in logarithmic steps relative to the requested run length. Full words are skipped through the same index. A highly fragmented heap can still require visiting every nonfull word.

The cursor retains next-fit order. A second search includes runs that start before the cursor and cross it. A run never wraps from the heap's end to its beginning. Releasing an already-free slot contributes zero to the returned count. The existing allocator mutex and resource-retirement sequence are unchanged.

## Correctness

The original boundary regressions remain in the allocator module. Additional tests compare 110,000 deterministic randomized operations with a separate slot-by-slot reference, checking every slot and the cursor after each operation. They include empty heaps, fixed reservations, partial words, arbitrary range updates, duplicate releases, fragmented runs, exhaustion, and wraparound. Exhaustive 16-bit patterns check the bit-parallel run matcher, and separate tests exercise propagation through three availability levels.

Run the integrated allocator tests with:

```powershell
cargo test --locked -p kovak-gpu --lib descriptor::slots
```

## CPU benchmark

The benchmark imports the actual renderer allocator and requires no GPU. Workloads cover single-slot churn, mixed-size table churn, scattered reuse in a nearly full heap, and unsuccessful contiguous requests in a fragmented heap. Setup is excluded from timing. Each workload warms up once and reports the median of seven samples, including both allocation and release work where applicable. Checksums expose changes in allocation results.

Run it independently of the graphics dependencies:

```powershell
New-Item -ItemType Directory -Force target | Out-Null
rustc -O --edition 2024 engine/renderer/benches/descriptor_slots.rs -o target/descriptor-slots-bench.exe
.\target\descriptor-slots-bench.exe
```

The benchmark is also a Cargo bench target named `descriptor_slots`. Direct compilation avoids rebuilding the renderer's graphics dependencies. Compiler flags, CPU, background activity, and instruction layout affect nanosecond timings. These workloads measure allocation overhead, not frame rate, graphics correctness, or title compatibility.

Measured on Windows x64 with an AMD Ryzen 5 3600 and rustc 1.98.1 using `-O`, against the allocator from commit `6d3e3fd`. Both implementations used the same harness and flags. The table reports the median of three runs, alternating implementation order; each run used the seven-sample procedure above. All allocation checksums matched.

| Workload | Previous | Current |
| --- | ---: | ---: |
| Single-slot churn | 6.73 ns/op | 6.93 ns/op |
| Mixed-size table churn | 13.62 ns/op | 12.30 ns/op |
| Nearly full heap | 61.47 ns/op | 18.63 ns/op |
| Fragmented failed request | 235.48 µs/op | 41.41 µs/op |

The single-slot case increased by 0.20 ns in this measurement. The other cases decreased, with the largest improvements under heap pressure and fragmentation. These synthetic results need confirmation in title captures before drawing conclusions about overall rendering performance.
