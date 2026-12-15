# Upstream performance review

Reviewed skuza-oss/vodka main at 926b76cb0a93 (v0.7.5), including its v0.7.3/v0.7.4 changelog and the scheduling, descriptor and persistence commits. Source references and license credit are in [CREDITS](../CREDITS.md).

## Included changes

- A shared CPU policy selects 6 recording threads through 12 logical CPUs, 7 on 13–14, and 8 above that. Auto is the default for new launcher configurations; existing explicit 5–8 choices stay intact. Set Rendering threads to Auto to opt an existing configuration in. The runtime also accepts KOVAK_SUBRENDER_WORKERS=auto or 0. Build-specific limits still apply.
- DirectStorage defaults cap ordinary streaming at two workers through 16 logical CPUs, while preserving memory-based caps, dedicated E-core placement, and explicit worker overrides. Submission splitting uses the higher 512 weight threshold through 16 effective frame threads. The existing two/three-part choice and dependency-closed cut checks are unchanged.
- GPU detile uses 16 MiB arenas, enough for a complete 4096x4096 BC7 mip. Requests in one title frame may share an arena's tail. A different frame cannot append until every previous lease retires. Two arenas are the normal maximum; four are allowed only with a target of at least 12 GiB and 128 MiB of headroom. No new arena is created under streaming pressure or without room for one. Exhaustion and unsupported layouts fall back to CPU detile. This trades some available tail space for predictable retirement.
- Idle arenas are pruned when subsequent streaming requests inspect the pool, after five seconds or immediately under pressure. Live GPU leases prevent retirement regardless of age. Allocation and destruction run outside the arena mutex. Failed or unwinding creation releases its admission guard.
- Atomic saves retain one synced temporary file across at most nine replacement attempts. Backoff totals at most 455 ms. Only access-denied/sharing-lock errors retry; disk-full and other errors return immediately. Settings and bindings compare the original text before every attempt and refuse to overwrite a detected external edit. This check is optimistic, not an interprocess transaction: an edit can still race the final check and rename.

## Existing and deferred work

Kovak already had logical/4 Opus worker sizing (up to four) and independent execution-speed/timer-resolution throttling requests. Its descriptor reader already parks after 32 spins rather than adopting upstream's later 2048-spin regression.

This is a targeted integration, not a merge of every upstream feature. Promoted shader binding packs, the corresponding rain buffer-barrier rewrite, experimental Frame Warp/DLSS runtimes, Linux launcher replacement, and large ray-tracing/audio decoder rewrites require separate integration and hardware validation. Their results are not claimed for Kovak.

## Verification and performance limits

CPU policy tests cover boundaries, memory caps and overrides. Arena tests cover concurrent non-overlapping ranges, frame retirement, creation failure/unwind, pressure and off-lock destruction. Save tests exercise transient retries, exhaustion, temporary-file cleanup, external edits and an actual Windows sharing lock. The opt-in detile GPU test compares BC1/BC7 through full 4K against the CPU result and checks D3D12 debug messages.

No gameplay FPS advantage over upstream has been established. Keep title shader and PSO caches; this batch changes no title shader translation, cache format, replacement pack, or cache-key settings.

Validation for this batch: the full runtime/CLI checks, 61 frontend tests, TypeScript/Vite production build, 149 native launcher tests (two opt-in tests ignored), packaging fixtures, and a 1,100-file source privacy scan passed. The expanded GPU detile comparison also passed on the physical RX 6600 with the D3D12 debug layer. No gameplay benchmark was run.
