# sietch logo

The Barchan S: two dunes on a tile with its top-left and bottom-right corners
cut. All files are plain vector paths, with no fonts.

| File | Use |
|---|---|
| `sietch-logo-dark.svg`, `sietch-logo-light.svg` | Tile and SIETCH wordmark (144×32), for dark and light backgrounds. The README header uses these. |
| `sietch-icon-dark.svg`, `sietch-icon-light.svg` | Tile alone (32×32), for avatars and launchers. |
| `sietch-mark.svg` | The S alone, in `currentColor`. |
| `sietch-icon-bracket-dark.svg`, `sietch-icon-bracket-light.svg` | The S in a bracketed console frame. |

The favicon (`web/public/favicon.svg`, copied to `site/favicon.svg`) follows
the reader's light or dark setting. The web UI draws the tile with its own
`--accent` and `--surface` colours in `Logo` (`web/src/components/ui.tsx`);
keep its paths in step with these files.

| Colour | Dark | Light |
|---|---|---|
| Accent | `#ff8c1a` | `#a84c00` |
| Surface | `#0c0705` | `#f9f4ec` |
| Ink | `#ffe7c8` | `#1f140b` |
