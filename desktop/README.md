# Launcher

Run `pnpm install --frozen-lockfile`, then `pnpm run dev`.

`pnpm run build` checks TypeScript and builds the frontend. `pnpm run test` runs the regression suite. Native builds also need the Rust and Windows development toolchains.

- `src/main.ts`: view orchestration, events, and settings coordination.
- `src/domain/`: bounded console state and mod models.
- `src/views/`: window shell, Play, setup, and mods markup.
- `src/components/`: shared controls and icons.
- `src/config/`: settings metadata and palettes.
- `src/runtime/`: runtime selection and performance data parsing.
- `src/platform/`: typed native command/event contracts, transport, and display preferences.
- `src/styles/`: shared and view styles.
- `src/locales/`: translations.
- `src-tauri/src/application/`: native use cases, operation gates, and per-feature IPC adapters.
- `src-tauri/src/process/launch/`: launch-plan construction; `process.rs` owns OS process behavior.

View IDs and `data-*` attributes connect to the delegated event handlers in `main.ts`. Keep those bindings and saved settings keys stable when changing layouts.
