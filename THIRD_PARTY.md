# Distribution notices

The MIT license in LICENSE covers the Rust project, its original artwork and the Stream Deck plugin code. Keep the following notices with distributions. Third-party components retain their own licenses.

## Artwork and hardware

- Faynominaal created the original Studio icon and authorized its use under MIT. The six North Pole animations are original project artwork. The documentation shows Studio with example scenes.
- The BK-Light driver credits Puparia (Pupariaa), copyright 2025, under MIT. See LICENSE-BK-LIGHT.txt in the archive or plugins/bk-light in the source.
- Platform names and symbols identify compatible services. Trademarks belong to their owners. No affiliation or endorsement is implied. Artwork loaded from accounts, sports feeds, emote providers or local files is outside this distribution. Check its terms before sharing a project.

## Fonts

- Tiny5 by the Tiny5 Project Authors is distributed under the SIL Open Font License 1.1. See OFL-Tiny5.txt.
- Studio Interface JP, KR, SC and TC are renamed Regular subsets of [Noto Sans JP, KR, SC and TC](https://github.com/google/fonts/tree/main/ofl), limited to interface and calendar characters. Copyright 2014–2021 Adobe, with Reserved Font Name “Source”. The subsets remain under the SIL Open Font License 1.1 in OFL-Interface.txt. Both OFL notices are in plugins/sources/fonts or the archive's licenses folder.
- egui's Hack Regular is copyright 2018 Source Foundry Authors and includes Bitstream Vera and public domain DejaVu work. See Hack-Regular.txt. Noto Emoji is copyright 2013 Google Inc., SIL Open Font License 1.1 (OFL.txt). Ubuntu Light is copyright 2011 Canonical Ltd., Ubuntu Font Licence 1.0 (UFL.txt). Emoji Icon Font is copyright 2014 John Slegers, MIT (emoji-icon-font-mit-license.txt). These files come from epaint_default_fonts and accompany binary releases.

## Dependencies

THIRD-PARTY.txt indexes the locked Rust dependencies by version, declared license and notice number, including other platforms and build tools. Where there is a choice, Studio uses the permissive option for self_cell (Apache-2.0) and r-efi (MIT). A package listing several licenses with AND requires all applicable terms. Rust library notices are under licenses/rust in the binary archives. The Stream Deck installer includes its own LICENSE and THIRD-PARTY.txt for bundled JavaScript. Node, FFmpeg and system fonts are not bundled.

### Corresponding source

Where used, release archives contain these unmodified source packages under licenses. The .crate files are gzip-compressed tar archives.

- [option-ext 0.2.0](https://static.crates.io/crates/option-ext/option-ext-0.2.0.crate) is licensed under MPL 2.0. Its source, including any modifications to those files, remains available under that license.
- [wayland-protocols-plasma 0.3.12](https://static.crates.io/crates/wayland-protocols-plasma/wayland-protocols-plasma-0.3.12.crate) includes KDE Wayland protocol descriptions. The blur protocol by Martin Gräßlin and Marco Martin (2015) is under LGPL 2.1 or later. The source archive includes the protocol files and COPYING.LIB. Their notices also appear in THIRD-PARTY.txt.

To rebuild with changes, start with the source for the same release tag. Extract the relevant archive, then add a path override under `[patch.crates-io]` in the workspace Cargo.toml, for example `wayland-protocols-plasma = { path = "wayland-protocols-plasma-0.3.12" }`. Run `cargo build --release --workspace` to resolve the local copy and relink. Modification and reverse engineering for debugging such changes are permitted.
