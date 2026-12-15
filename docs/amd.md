# Radeon support

Radeon support remains experimental. Version 1.1.0 targets VRAM pressure and shader correctness. These changes do not establish a gameplay FPS increase.

## Memory pressure

Above the runtime's target but below the effective VRAM budget, automatic streaming pressure still stops at level 2 to protect nearby texture detail. Sustained budget overflow now permits levels 3 and 4, even without allocation refusals. An isolated spike shorter than eight consecutive frames does not raise pressure. After use falls, the existing slow recovery and bounce protection restore detail gradually. An explicit card-budget limit participates in the same policy.

Empty normal and fixed-tile GPU heaps now record their idle age. Under budget overflow, continuously empty heaps retire after one second. Ordinary target pressure on a small card retains the existing longer delay. In-use heaps are never trimmed.

Small-card local buffer-copy slabs have 16 MiB of slack above twice their live bytes, down from 64 MiB. Once use reaches the small-card target, existing slab space can still serve copies, but a new 16 MiB slab is refused. Large cards stop slab growth at their budget. Copies fall back to the existing individual-buffer path. Shared-memory slabs retain their independent accounting and growth policy. Replaced slab heaps are destroyed after releasing the allocator mutex.

These budget paths also apply to other vendors. They aim to reduce unnecessary VRAM retention and paging, rather than increase detail or change a player's saved settings.

## Shader and adapter fixes

- On RDNA 2, program `3e28ebd6128bd351` keeps dynamic descriptor indices per lane instead of forcing them through a first-lane read. Constant indices and already non-uniform handles retain their original behavior.
- `KOVAK_HEAP_NONUNIFORM=0` disables this workaround. `1` forces it for that program on any adapter. A comma-separated list of 16-digit hexadecimal program hashes replaces the default; add `default` to extend it. Use overrides only for a controlled driver comparison. Invalid or empty overrides retain the conservative default.
- Translation and warm-pipeline keys include the RDNA 2 flag, as well as the effective kill policy and descriptor override. Cached translations cannot cross those generation policies.
- RX 7600M XT (`0x73F0`) is classified as RDNA 3.
- The breakable-glass prepass remains enabled on the known RDNA 3 display IDs. It is skipped by default on RDNA 2 and RDNA 4 because upstream reports compiler faults. This can affect glass appearance. `KOVAK_AMD_GLASS_PREPASS=1` explicitly attempts compilation; `0` skips it.

## Validation

Regression tests cover sustained and transient budget overflow, pressure recovery, slab growth resumption, unique placement offsets, independent memory budgets, off-lock destruction, descriptor policy scope, GPU classification, and cache separation. Run `scripts/check.ps1` for the automated suite.

The v1.1.0 checks also passed the existing indirect-dispatch clamp/readback test on a physical RX 6600 (8 GB), including Shader Model 6.6, enhanced-barrier, and DXR capability checks. This exercises GPU execution without a game; it does not benchmark the new memory policy or establish an FPS gain. To repeat on a compatible Radeon, run `cargo test --lib -p kovak-gpu indirect::tests::amd_hardware_clamp_readback -- --ignored --exact --nocapture`.

A gameplay performance comparison requires the same scene, resolution, driver, upscaler, frame-generation state, and cache state. Use the [frame-capture tools](benchmarking.md) for comparable timed runs; report real-frame performance separately from frame generation. The capture tools refuse to declare a regression check passed when the measurement is incomplete or too short by default.

## Source

Adapted from [VGLALALA/vodka-rdna](https://github.com/VGLALALA/vodka-rdna), specifically commits [9cd83d07](https://github.com/VGLALALA/vodka-rdna/commit/9cd83d07bdcdc666d266bd4b6775ce0407bed4ef) and [20b03d55](https://github.com/VGLALALA/vodka-rdna/commit/20b03d55a2f4e34706585714f9836d8be279c4a4). The descriptor policy originates in ka1qux/clancy-larp `d2050385`. See [CREDITS.md](../CREDITS.md) for the complete source lineage.
