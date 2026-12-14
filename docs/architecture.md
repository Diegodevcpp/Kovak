# Kovak source layout

Kovak separates executable entry points, desktop integration, runtime components, and build resources. The Rust package names remain stable so moving source files does not change the public crate interfaces.

```text
desktop/             Desktop launcher UI and native Tauri integration
engine/              Runtime libraries, grouped by responsibility
runtime/             kovak.exe entry point, commands, and title patches
resources/shaders/   Shader replacements and shared shader headers
vendor/              Third-party source, with original license notices
linux/               Linux and Proton launch helpers
scripts/             Checks, packaging, dependency setup, and icon exports
docs/                Runtime, architecture, and branding documentation
```

| Engine component | Responsibility | Rust package |
| --- | --- | --- |
| `foundation` | Configuration, input definitions, and storage policy | `kovak-core` |
| `executable`, `loader` | Executable formats, loading, and host execution | `kovak-pe`, `kovak-loader` |
| `services` | Console service implementations | `kovak-hle` |
| `renderer`, `pipelines` | Graphics translation, memory, and pipeline caching | `kovak-gpu`, `kovak-pipeline` |
| `translation` | Shader decoding and translation | `kovak-shader` |
| `assets`, `compression`, `audio` | Asset formats and media decoding | `kovak-formats`, `kovak-deflate`, `kovak-opus` |
| `title`, `viewport` | Title integration, controls, and display patches | `kovak-game`, `kovak-ultrawide` |
| `telemetry` | Profiling integration | `kovak-tracy` |

The executable keeps inspection commands in `runtime/src/commands/` and title patches in `runtime/src/patches/`. Renderer diagnostics live in `engine/renderer/src/diagnostics/`; desktop hardware detection lives in `desktop/src-tauri/src/system/`.

Rust module paths preserve existing interfaces across those file moves. Executable names, launcher commands, and the portable release layout remain unchanged. `scripts/check.ps1` runs runtime and desktop checks; `scripts/tests/build-release.ps1` verifies packaging without a compiler or game files.

Upstream authorship, source references, and license notices remain in [CREDITS.md](../CREDITS.md) and the vendor sources.
