<p align="center">
  <img src="desktop/public/kovak-wordmark.png" alt="Project Kovak" width="760">
</p>

# Project Kovak

A Windows x64 compatibility runtime and launcher for an Xbox Series title. Supply your own game files; the project does not include game assets, saves, or proprietary SDK binaries.

[Discord](https://discord.gg/dUcuEpdCuH)

## Requirements

- Windows 10 or 11 x64 and an x86-64-v3 CPU with AVX2.
- A Direct3D 12 GPU with Shader Model 6.6 and enhanced barriers. Radeon support is experimental; Intel graphics remain unverified.
- Microsoft Edge WebView2 for the desktop launcher.
- The matching graphics runtimes, available through the launcher's Runtimes page.

## Install

Use the repository's Releases page for prebuilt downloads.

1. Verify `KOVAK-Setup.exe` or `kovak-win64.zip` against the release's `SHA256SUMS.txt`.
2. Install or extract into a writable folder outside the game directory.
3. Keep `kovak-launcher.exe`, `kovak.exe`, and `shader-replace` together.
4. Open the launcher, choose the game folder, and install the recommended runtimes.

Changes save automatically. Use Settings for graphics, controls, and paths. The launcher also provides shader preparation, mod management, and logs.

Create an empty `kovak-portable.txt` beside the launcher to keep its configuration there. Install updates manually as a matching launcher and runtime pair; in-app updates are disabled until a release source is configured.

## Build

The runtime needs the Rust toolchain in `rust-toolchain.toml`, Visual Studio C++ Build Tools, the Windows SDK, and an x64 DirectX Shader Compiler. Set `DXC` if the compiler is not on PATH. The launcher also needs Node.js 24 and pnpm 11. NSIS is required only for the Windows installer.

```powershell
pnpm --dir desktop install --frozen-lockfile
pnpm --dir desktop run build
pnpm --dir desktop run test
```

Run `scripts/check.ps1` for the runtime and native launcher checks. Commit source changes before running `scripts/build-release.ps1`, which builds and packages both executables from that commit. Pass `-SkipInstaller` for a portable package. Build output and downloaded dependencies are generated locally and are excluded from Git.

## Documentation

- [Source layout and component boundaries](docs/architecture.md)
- [Runtime profiles and custom launchers](docs/launch-profiles.md)
- [Frame capture and benchmark comparison](docs/benchmarking.md)
- [Radeon changes and testing](docs/amd.md)
- [Pipeline scheduling and bounded shader reuse](docs/runtime-reuse.md)
- [Recent upstream review and integration scope](docs/upstream-review.md)
- [Runtime settings and command-line usage](docs/runtime.md)
- [Linux setup](linux/README.md)
- [Launcher development](desktop/README.md)
- [Changes](CHANGELOG.md)
- [Brand assets](docs/branding.md)

## Credits

Project Kovak is derived from VODKA and builds on the upstream work credited below.

- **[VODKA](https://github.com/skuza-oss/vodka)** — skuza and contributors; the source project from which Project Kovak is derived.
- **[LARP](https://github.com/larpcity/larp)** — LarpCity and contributors; upstream runtime, renderer, shader, Linux, performance, and correctness improvements, including contributions carried through CNF and community branches.
- **[XCL](https://github.com/ivall/xcl)** — ivall and contributors; a reference for title behavior used for fixes implemented in VIctory.

See [CREDITS.md](CREDITS.md) for full attribution, including VIctory, the LARP branches, and other contributors and dependencies.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE) and [CREDITS.md](CREDITS.md) for source credits and third-party notices.
