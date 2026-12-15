# Runtime frame capture and benchmark reports

Kovak can record application present intervals while a title runs, then analyze or compare the files without starting a game or creating a graphics device. Capture is optional and is off by default.

## Record a run

Choose a new capture filename outside the source checkout. Existing files are never overwritten.

```powershell
.\kovak.exe run 'D:\Games\Title\game_scarlett_master.exe' --execute --frame-capture 'D:\Benchmarks\kovak-a.kovak-frames.csv' --capture-seconds 60
```

For the desktop launcher or a custom launch tool, put these values in `kovak.env` beside `kovak.exe`, or set them in the process environment before launching:

```text
KOVAK_FRAME_CAPTURE='D:\Benchmarks\kovak-a.kovak-frames.csv'
KOVAK_CAPTURE_SECONDS=60
```

The duration begins at the first captured interval. Without a duration, recording ends when title execution returns. With a duration, sampling stops at that limit and the background writer drains and finalizes the file while the game continues. Normal shutdown also drains the writer. A process crash or forced termination may leave an incomplete file.

The capture contains a public build identifier, relative microsecond timestamps, frame intervals, startup flags, draw/pipeline counters, and existing preparation/wait/copy counters. It does not automatically collect a hostname, username, email, GPU model, absolute path, or game location. Inspect a report before sharing it; your chosen filename can still contain personal information.

## Summarize and export

```powershell
.\kovak.exe benchmark validate 'D:\Benchmarks\kovak-a.kovak-frames.csv' --require-complete
.\kovak.exe benchmark summarize 'D:\Benchmarks\kovak-a.kovak-frames.csv' --skip-seconds 10 --duration-seconds 40 --target-fps 144
.\kovak.exe benchmark summarize 'D:\Benchmarks\kovak-a.kovak-frames.csv' --json --output 'D:\Benchmarks\report.json' --timeline 'D:\Benchmarks\timeline.csv' --hitches 'D:\Benchmarks\hitches.csv'
```

`--skip-seconds` and `--duration-seconds` select whole intervals. An interval crossing either boundary is excluded. Pipeline-startup intervals are excluded unless `--include-startup` is supplied. A changed startup flag therefore changes the selected frame count.

Timeline buckets default to one second and can be changed with `--bucket-seconds`. Frames ending exactly on a bucket boundary belong to the preceding bucket. The entire interval is assigned by its ending timestamp; intervals are not split or invented across buckets. Empty buckets are absent. Timeline FPS uses selected intervals in each bucket rather than treating uncovered time as additional measured frames.

The hitch threshold defaults to 50 ms and can be changed with `--hitch-ms`. Consecutive selected intervals at or above the threshold form one episode. A short interval, a missing sequence, or an excluded interval ends the episode. The default report retains details for 10,000 episodes and reports how many additional episodes were omitted; total hitch counts still include them.

Exact percentile storage defaults to two million intervals. `--max-frames` changes that bound, up to ten million. Exceeding a sample or timeline limit fails explicitly rather than silently downsampling. Select a shorter window or use larger timeline buckets for long captures.

## Metric definitions

- **Average FPS:** selected frame count divided by the sum of selected intervals. It is not the arithmetic mean of instantaneous FPS values.
- **p50/p90/p95/p99/p99.9:** nearest-rank percentiles of interval durations, where a larger value means a longer frame interval.
- **1% low FPS:** the inverse of the arithmetic mean of the slowest `ceil(N × 0.01)` intervals. At least one sample is used. The 0.1% low uses the slowest `ceil(N × 0.001)`.
- **Over budget:** interval strictly exceeds one, two, or three times `1 / target_fps`.
- **Coverage:** sum of selected intervals divided by the elapsed span from the beginning of the first selected interval to the end of the last. Excluded phases or missing samples can reduce it.
- **Worker counters:** observed preparation, GPU wait, pipeline wait, and other work. Workers and nested waits overlap. Do not sum or subtract them to claim a disjoint CPU/GPU frame-time breakdown.
- **Pipelines:** a snapshot of pipelines currently being compiled at each sample, not a count of newly compiled pipelines. Its accumulated value describes sampled compilation pressure.

These intervals come from the runtime's existing present-counting boundary. They are not direct GPU timestamp queries, monitor scanout measurements, or a separate count of frames synthesized by DLSS/FSR/XeSS frame generation. External overlays may report different FPS.

## Compare two runs

Use the same game build, settings, route, camera movement, hardware, driver, background workload, warmup, and cache state for both runs. Repeat the route several times. The tool cannot determine whether two files represent equivalent gameplay or truthful measurements.

```powershell
.\kovak.exe benchmark compare 'D:\Benchmarks\baseline.csv' 'D:\Benchmarks\candidate.csv' --skip-seconds 10 --duration-seconds 40 --tolerance-percent 5 --json
```

The comparison evaluates average FPS, 1% low FPS, p95 intervals, and p99 intervals. A regression in any of them wins over an improvement in another. The tolerance is a policy threshold, not a statistical confidence interval. An isolated run does not establish a universal performance gain.

By default, both captures must be complete, contain at least 300 selected frames and five seconds of selected interval time, and have no dropped samples. Otherwise the verdict is `inconclusive`. `--minimum-frames` and `--minimum-seconds` change the sample requirements. `--allow-incomplete` and `--allow-dropped` override the quality checks; JSON and text reports explicitly disclose these overrides and capture quality.

`--fail-on-regression` returns a nonzero exit status for a regression or an inconclusive result. Without it, valid analysis succeeds regardless of the verdict. Invalid protocol data always fails. Use the flag for an explicitly configured regression gate:

```powershell
.\kovak.exe benchmark compare baseline.csv candidate.csv --fail-on-regression
```

## File format and failure behavior

The UTF-8 CSV begins with `# kovak-frame-capture,1`, a sanitized public build ID, and a fixed column schema. Values are unsigned decimal integers. There is no free-form metadata field. The parser limits rows to 4 KiB, checks counters and flags, and requires increasing sequences and timestamps. A clean footer balances submitted, written, and dropped frame counts.

Recording uses a bounded queue of 4,096 frames and a background writer. A full queue drops a sample immediately rather than waiting for disk space. Every attempt receives a sequence number, and clean completion reports dropped samples. This makes backpressure visible; it does not make a lossy trace suitable for performance claims. Sampling still has CPU and synchronization overhead, so compare captures using the same recording method.

An intact prefix without a footer can be summarized as incomplete; malformed or partially written rows are rejected. `validate --require-complete` requires orderly completion. Report output files use exclusive creation and never replace a capture or previous report.

JSON uses the `kovak-benchmark-1` and `kovak-comparison-1` schemas. Accumulated counters that can exceed 64 bits are decimal strings to prevent JavaScript integer rounding. Other counters and timestamps are integers, and calculated rates are finite decimal numbers.

## Development checks

The measurement crate is independent of Windows and graphics APIs. Its production code has no external dependencies. JSON parsing is used only by its tests. `scripts/check.ps1 -Scope Runtime` and the Linux library workflow include these checks.

Tests cover protocol boundaries, malformed input, interrupted captures, bounded queues, timed finalization, exact quantiles, randomized statistical references, warmup/window selection, hitch episodes, quality gates, renderer sampling, and actual CLI subprocesses. Synthetic captures prove the tool's behavior, not title compatibility or performance.
