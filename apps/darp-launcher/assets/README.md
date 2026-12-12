# Darp launcher assets

Built into `Darp.exe`: the fonts by `src/fonts.rs` (`include_bytes!`), the
icon by `build.rs` (`darp.rc`, compiled with the Windows SDK's `rc.exe`).

| File | What it is | Source | Licence |
| --- | --- | --- | --- |
| `fonts/BarlowCondensed-Bold.ttf` | Barlow Condensed Bold, version 1.408 | The Barlow project, <https://github.com/jpt/barlow> | SIL Open Font License 1.1, `fonts/BarlowCondensed-OFL.txt` |
| `fonts/BarlowSemiCondensed-Medium.ttf` | Barlow Semi Condensed Medium, version 1.408 | The Barlow project, <https://github.com/jpt/barlow> | SIL Open Font License 1.1, `fonts/BarlowSemiCondensed-OFL.txt` |
| `fonts/BarlowSemiCondensed-SemiBold.ttf` | Barlow Semi Condensed SemiBold, version 1.408 | The Barlow project, <https://github.com/jpt/barlow> | SIL Open Font License 1.1, `fonts/BarlowSemiCondensed-OFL.txt` |
| `fonts/BarlowCondensed-OFL.txt`, `fonts/BarlowSemiCondensed-OFL.txt` | The fonts' licence text | Shipped with the fonts | - |
| `darp.ico` | The Darp icon: 16, 24, 32, 48, 64 and 256 px | Drawn for Darp: a rounded square in the Play gradient (`#7c3aed` to `#db2777`) with a white "D" set in Barlow Condensed Bold. No third-party or game art | This repository's licence (GPL-3.0-or-later) |
| `darp.rc` | Names `darp.ico` as icon 1 of `Darp.exe` | Darp | This repository's licence |

## The fonts

Copyright 2017 The Barlow Project Authors (https://github.com/jpt/barlow).
No Reserved Font Name is declared. The font files are unmodified copies.
The OFL allows the fonts to be bundled and embedded with software, provided
each copy carries the copyright notice and the licence. Each font's own
`name` table holds the notice and a one-line licence statement with the
OFL's address, in the files here and in the copies built into `Darp.exe`;
the two OFL files here are the full licence text.
