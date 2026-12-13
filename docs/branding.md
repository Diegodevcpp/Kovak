# Project Kovak branding

The supplied identity combines a beveled silver K, a lime orbit, and the KOVAK wordmark. Use the complete wordmark for wide placements and the K with its orbit for square app icons. Keep each asset's proportions and transparency.

## Assets

- [Wordmark](../launcher/public/kovak-wordmark.png): the original supplied PNG, preserved without modification. Used by the launcher and repository README.
- [Square mark](../launcher/public/kovak-mark.png): the K and orbit prepared for app icons and the browser favicon.
- [Windows icon](../launcher/src-tauri/icons/icon.ico): the square mark exported at 16, 20, 24, 32, 48, 64, 128, and 256 pixels. The launcher and Windows installer both use this icon.

The title bar provides a dark background so the silver wordmark remains legible with every selectable theme. The default Kovak palette uses lime `#8cff00`, charcoal `#0c0f0b`, and silver-white `#f4f6f0`. The stored default preset ID remains `ember`, preserving existing settings and custom palette support.

## Icon preparation

The square mark was prepared with the built-in imagegen tool, using the supplied wordmark as the edit target. The generation brief was:

> Extract only the large left emblem: the metallic silver stylized K and neon lime orbit ring. Remove the wordmark and unused transparent space. Center the same emblem on a square transparent canvas. Preserve the K geometry, orbit angle, silver material, lime color, bevels, and identity. Do not redesign the logo or add text, symbols, backgrounds, or lighting effects.

To export the Windows icon again after replacing the square PNG, run:

```powershell
.\scripts\export-brand-icons.ps1
```

The script performs size and file-format conversion only. Keep the original supplied wordmark as the source of truth for the brand.
