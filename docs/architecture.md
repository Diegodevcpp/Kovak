# Application and engine boundaries

Kovak keeps the compatibility engine's public interfaces stable while separating application policy, native transport, and process execution. Forked engine and vendor code retain their source attribution in [CREDITS.md](../CREDITS.md).

```text
runtime/src/
  main.rs              Composition root
  cli.rs               Command-line grammar and compatibility aliases
  startup.rs           Profile resolution, allocator, logging, telemetry
  application/         Command use cases
  commands/            Inspection and configuration commands
  patches/             Title-specific integration

engine/
  configuration/       Shared profile parser, precedence, and LaunchPlan
  foundation/          Data locations, input definitions, storage policy
  pipelines/           Conversion contracts, artifact cache, work coalescing
  renderer/            Graphics compatibility and host D3D12 integration
  translation/         Shader decoding, IR, and code generation
  services/            Console services and saved title settings
  executable/, loader/ Executable parsing and host execution
  assets/, compression/, audio/, title/, viewport/, telemetry/

desktop/src/
  main.ts              View orchestration and delegated events
  domain/              Console state and mod data, independent of the DOM
  platform/contracts.ts Typed requests, responses, and process events
  platform/native.ts   Tauri transport adapter
  views/, components/, config/, runtime/, styles/, locales/

desktop/src-tauri/src/
  main.rs              Window lifecycle and command registration
  application/         Settings-write and operation policy
  application/commands/ Session, preferences, execution, maintenance, mods,
                        files, and update IPC adapters
  process/launch/      Storage, graphics, input, and argument plan phases
  process.rs           Platform process adapter, streaming, cancellation
  system/              CPU and hardware detection
```

## Launch flow

```mermaid
flowchart LR
  CLI[CLI parser] --> Startup[Profile and process startup]
  Startup --> UseCases[Runtime commands]
  UI[Desktop views] --> Contract[Typed IPC contract]
  Contract --> Services[Native application services]
  Services --> Builder[Launch builder]
  Builder --> Plan[Shared LaunchPlan]
  Plan --> Adapter[Platform process adapter]
  Adapter --> CLI
  UseCases --> Engine[Compatibility engine]
```

The CLI parser does not initialize graphics or modify the environment. Startup resolves profile data before logging, mods, telemetry workers, or title execution begin. Commands then call existing engine interfaces. `--profile FILE` and the default `kovak.env` allow custom launchers to use the same runtime configuration; see [launch profiles](launch-profiles.md).

The desktop passes through named IPC adapters. `Launcher` owns settings serialization and the operation gates used by process starts, save imports, and mod changes. Runtime installation retains the same operation lock. Launch preparation preserves path validation, bindings initialization, optional runtime discovery, and existing error messages. It produces a `LaunchPlan`; the platform adapter applies that plan and owns stdio and Windows process flags.

`NativeCommands` ties command names to request and result types, so call sites cannot supply an unrelated result type. A regression test checks that every desktop command has exactly one registered Rust endpoint. Rust and TypeScript payload models remain explicit and must be updated together.

## Conversion work

The post-v1.0.0 shader graph engine, preparation queue, renderer stage index, and checked shader-cache repair are described in [runtime core changes](runtime-core-changes.md).

`Converter` and existing content-addressed cache keys are unchanged. Cloned cache handles share an in-flight registry keyed by conversion identity. Concurrent misses for the same key wait for one producer, then read the completed artifact. Different keys remain independent. Weak registry entries are reclaimed, failed conversions can be retried, and write-then-rename publication keeps partial output out of the cache. `Cache::convert` reports cache reuse separately from new conversion work; `get_or_convert` remains compatible with existing callers.

## Validation

`engine/measurement/` provides portable frame capture, streaming protocol validation, interval statistics, hitch timelines, and comparison policy. The renderer's `performance` module supplies opt-in samples; `kovak benchmark` analyzes captures without initializing graphics. See [benchmarking](benchmarking.md).

The renderer's dynamic descriptor allocator is implemented in `engine/renderer/src/descriptor/slots.rs`. A hierarchical index skips full bitmap words, and bit-parallel matching finds contiguous runs within candidate words. Allocation order, fixed slots, resource retirement, and heap boundaries are preserved. See [descriptor allocation](descriptor-allocation.md) for the design, compatibility tests, and CPU benchmark.

`scripts/check.ps1` runs shared configuration, engine, CLI, frontend, and native desktop checks. CLI integration tests start the actual binary to exercise profiles, explicit overrides, legacy variables, and discovery from another working directory. Desktop regressions cover deferred saves, stale replies, bindings, translated controls, mod actions, and console retention. Packaging fixtures verify the profile example and guide are shipped while personal `kovak.env` files remain outside package updates.

`resources/shaders/`, `vendor/`, and the remaining inherited runtime algorithms retain their attribution. The descriptor allocator and application changes do not constitute an independent engine rewrite. Automated checks do not establish gameplay or performance equivalence on every GPU.
