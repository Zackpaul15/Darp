# Darp launcher assets

Built into `Darp.exe`: the fonts by `src/fonts.rs` and the background picture
by `src/ui/picture.rs` (`include_bytes!`), the icon by `build.rs` (`darp.rc`,
compiled with the Windows SDK's `rc.exe`).

| File | What it is | Source | Licence |
| --- | --- | --- | --- |
| `fonts/BarlowSemiCondensed-Medium.ttf` | Barlow Semi Condensed Medium, version 1.408 | The Barlow project, <https://github.com/jpt/barlow> | SIL Open Font License 1.1, `fonts/BarlowSemiCondensed-OFL.txt` |
| `fonts/BarlowSemiCondensed-OFL.txt` | The font's licence text | Shipped with the font | - |
| `fonts/SquadaOne-Regular.ttf` | Squada One Regular, version 1.001 | Google Fonts, <https://github.com/google/fonts> (`ofl/squadaone`) | SIL Open Font License 1.1, `fonts/SquadaOne-OFL.txt` |
| `fonts/SquadaOne-OFL.txt` | Squada One's licence text (`OFL.txt` in `ofl/squadaone`, renamed) | Shipped with the font | - |
| `background.jpg` | The launcher's background picture, 1672×941, sRGB JPEG (quality 86, no metadata) | Darp's own artwork, supplied by the project owner on 2026-12-14 (resized from 1670×941 to the launcher's size) to replace the first picture of 2026-12-12; owner approved shipping it with Darp. | All rights reserved by the project owner; shipped with Darp |
| `darp.ico` | The Darp icon: 16, 24, 32, 48, 64 and 256 px | Drawn for Darp: a rounded square in the Play gradient (`#7c3aed` to `#db2777`) with a white "D" set in Barlow Condensed Bold. No third-party or game art | This repository's licence (GPL-3.0-or-later) |
| `darp.rc` | Names `darp.ico` as icon 1 of `Darp.exe` | Darp | This repository's licence |

The DARP and PLAY letters are not a font or a file here: they are Darp's own
drawn shapes, as path data in `src/ui/logo.rs`.

The window draws its text with DirectWrite (`src/ui/text.rs`): Squada One for
labels and Barlow Semi Condensed Medium for sentences and values. The other
Barlow faces the old window used (Barlow Condensed Bold, Barlow Semi
Condensed SemiBold) and their licence copy were removed when its controls
went (Task 11). The icon's "D" was drawn once in Barlow Condensed Bold; the
icon is a picture and holds no font.

## The fonts

Barlow: Copyright 2017 The Barlow Project Authors
(https://github.com/jpt/barlow). No Reserved Font Name is declared.

Squada One: Copyright (c) 2011, Admix Designs (http://www.admixdesigns.com/),
with Reserved Font Names "Squada" and "Squada One". Because of the Reserved
Font Names, a modified version may not use those names; the file here is not
modified.

The font files are unmodified copies. The OFL allows the fonts to be bundled
and embedded with software, provided each copy carries the copyright notice
and the licence. Each font's own `name` table holds the notice and a one-line
licence statement with the OFL's address, in the files here and in the copies
built into `Darp.exe`; the OFL files here are the full licence text.
