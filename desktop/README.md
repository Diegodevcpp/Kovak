# Launcher

Run `pnpm install --frozen-lockfile`, then `pnpm run dev`.

`pnpm run build` checks TypeScript and builds the frontend. `pnpm run test` runs the regression suite. Native builds also need the Rust and Windows development toolchains.

- `src/main.ts`: state, events, settings persistence, and native commands.
- `src/views/`: window shell, Play, setup, and mods markup.
- `src/components/`: shared controls and icons.
- `src/config/`: settings metadata and palettes.
- `src/runtime/`: runtime selection and performance data parsing.
- `src/platform/`: native display preferences.
- `src/styles/`: shared and view styles.
- `src/locales/`: translations.
- `src-tauri/`: native launcher code.

View IDs and `data-*` attributes connect to the delegated event handlers in `main.ts`. Keep those bindings and saved settings keys stable when changing layouts.
