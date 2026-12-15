# Runtime launch profiles

The runtime can load overrides without the desktop launcher. Copy `kovak.env.example` to `kovak.env` beside `kovak.exe`, then uncomment and edit the settings you need:

```text
KOVAK_FRAME_RATE=144
KOVAK_RESOLUTION=3840x2160
```

The file is found beside the executable regardless of the launcher's working directory. A custom Linux launcher can keep using its existing Wine or Proton command. The frame-rate value sets a cap, not a performance guarantee.

To select another file, pass `--profile FILE` before or after the subcommand, or set `KOVAK_PROFILE` in the process environment. An explicit `--profile` takes priority over `KOVAK_PROFILE`. Under Wine/Proton, explicit profile paths must use the Windows mapping visible to the runtime, for example `Z:\home\me\profiles\4k.env`. Using the default file beside the executable avoids this path conversion.

Values resolve in this order:

1. An existing `KOVAK_*` process environment variable.
2. The corresponding legacy `LARP_*` process environment variable.
3. The selected profile.
4. The runtime's existing defaults and saved title settings.

Desktop launch options that are passed as process environment variables retain priority. Profile overrides for title settings take precedence over `settings.ini`; remove an override to restore control through the game's settings menu. Diagnostic and tuning overrides the launcher does not manage continue through to the runtime. The shared launch plan records its arguments and environment changes before the platform adapter creates the process.

Profiles accept uppercase `KOVAK_*` names and legacy `LARP_*` aliases. Blank lines, `#` comments, optional `export ` prefixes, and single/double quoted values are supported. Quotes preserve literal paths; shell expansion, command substitution and escape processing are not performed. Other variable namespaces, duplicate names, malformed quotes, NUL characters, invalid UTF-8 and files over 64 KiB are rejected. Invalid explicit profiles stop startup before any overrides are applied.

`kovak.env` is a personal file excluded from Git and package updates. The distributed example has every setting commented out.
