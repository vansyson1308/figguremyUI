# Attribution

Every asset bundled in this repository (images, icons, fonts, data files) is listed here with its
author, source and licence. `cargo xtask assets` fails if a file under `assets/`, `docs/brand/` (no longer present) or
`docs/images/` is missing from this list.

FigCraft's user-interface icons are drawn in code (`crates/ui-egui/src/icons.rs`): original work,
MIT OR Apache-2.0. No third-party icon sets are used.

## Assets in this repository

| Path | Author | Source | Licence | Notes |
|---|---|---|---|---|
| `assets/app-icon/` (all files: `figguremyui.svg`, `figguremyui-small.svg`, `figguremyui-*.png`, `figguremyui.ico`, `hicolor/`) | Figgure My UI contributors | Original work made for Figgure My UI from simple shapes (a screen card and a check card on a tile), see [`assets/app-icon/README.md`](assets/app-icon/README.md); derived files rendered from the masters (`cargo xtask icon`) | MIT OR Apache-2.0, [`assets/app-icon/LICENSE.txt`](assets/app-icon/LICENSE.txt) | Figgure My UI app icon; no third-party material. Replaces FigCraft's chameleon icon, which stays in the repository history only |
| `docs/images/` (screenshots and exports from upstream: `shot-*.png`, `art-*.png`) | FigCraft contributors | Screenshots of FigCraft showing synthetic demo documents made in FigCraft, and PNG exports of those documents by FigCraft's renderer | MIT OR Apache-2.0 | No third-party artwork |
| `docs/images/m11-editor-signup.png`, `docs/images/m11-presenter-signup-error.png`, `docs/images/m11-panel-findings.png`, `docs/images/m11-dashboard-1440.png`, `docs/images/m11-dashboard-360.png`, `docs/images/m11-panel-proposals-dark.png` | Figgure My UI contributors | Window screenshots of Figgure My UI (release build of `f47cc033`, under a virtual display; `m11-editor-signup.png` and `m11-panel-findings.png` retaken 2026-11-20 from `9f05ba8e` after declared states were added) showing the synthetic example files in `examples/`, each state reached by clicks, keys and typing in the app (the proposal in the dark-theme shot was made by a second control connection acting as an agent) | MIT OR Apache-2.0 | Retaken 2026-11-19 after the rename (QC round 2); no third-party artwork, no personal data |
| `docs/images/m12-three-directions.png` | Figgure My UI contributors | Renders by Figgure My UI (`proto.snapshot`) of the synthetic example `examples/swim-signup-directions.figcraft` | MIT OR Apache-2.0 | No third-party artwork; text set in Inter (OFL-1.1) |
| `docs/images/m12-dashboard-before-after.png` | Figgure My UI contributors | Renders by Figgure My UI (`proto.snapshot`) of the synthetic example `examples/pantry-dashboard.figcraft`, before and after its redesign | MIT OR Apache-2.0 | No third-party artwork; text set in Inter (OFL-1.1) |
| `docs/images/m12-sizes-before-after.png` | Figgure My UI contributors | Renders by Figgure My UI (`proto.snapshot`) of the example prototypes at 320 px with longer and enlarged texts, before and after a repair | MIT OR Apache-2.0 | No third-party artwork; text set in Inter (OFL-1.1) |
| `docs/images/m12-covered-button-player.png`, `docs/images/m12-covered-button-panel.png` | Figgure My UI contributors | Window screenshots of Figgure My UI playing and editing the synthetic control sheet `examples/build/covered-button.jsonl`; in the first, three crops side by side with the tapped point ringed | MIT OR Apache-2.0 | No third-party artwork; text set in Inter (OFL-1.1) |
| `examples/*.figcraft` | FigCraft contributors | Synthetic demo documents built through FigCraft's command API; invented copy, shapes and vectors drawn from scratch, no images or embedded fonts | MIT OR Apache-2.0 | Text uses Inter (OFL, from craft-fonts or the system); no third-party artwork |

## Fonts (build input, not in this repository)

Release builds embed fonts from the optional craft-fonts build input
([storytold/craft-fonts](https://github.com/storytold/craft-fonts), `CRAFT_FONTS_DIR`). Its own
`ATTRIBUTION.md` and licence files are authoritative; the packages ship each font's licence.

| Family | Licence | Upstream |
|---|---|---|
| Inter | SIL Open Font License 1.1 | https://github.com/rsms/inter |
| Archivo | SIL Open Font License 1.1 | [Google Fonts / Archivo](https://github.com/google/fonts/tree/6c70c829f09ea345d3590406693220ea35c6553f/ofl/archivo) |
| Roboto, Montserrat, Lato, Open Sans, Poppins, Nunito Sans, Merriweather, Playfair Display, Carlito, Caladea | SIL Open Font License 1.1 | Google Fonts / upstream repositories (see craft-fonts) |
| Liberation Sans, Serif, Mono | SIL Open Font License 1.1 | https://github.com/liberationfonts |
| BIZ UDPGothic, BIZ UDMincho, Shippori Mincho, Noto Sans Arabic, Noto Sans Georgian | SIL Open Font License 1.1 | Google Fonts (see craft-fonts) |

The central catalog also contains Adobe-authored Source Sans 3 and Source Serif 4.
FigCraft filters both families from every build in accordance with its asset policy.

egui's default fonts (compiled into the `egui`/`epaint` crates) keep their own licences (OFL / Apache-2.0 / Ubuntu Font Licence); see those crates.

## egui dependency font icons

| Asset | Author | Source | Licence | Use |
|---|---|---|---|---|
| `epaint_default_fonts::EGUI_ICONS`, `epaint_default_fonts::EMOJI_ICON` (dependency font inputs) | John Slegers | [egui 6d518fc7](https://github.com/storytold/egui/tree/6d518fc799681571963842f95b55a6b68431b15a/crates/epaint_default_fonts/fonts), [emoji-icon-font](https://github.com/jslegers/emoji-icon-font) | MIT (Copyright (c) 2014 John Slegers; full upstream text in `NOTICE`) | egui-icons.ttf is the five-glyph subset, included by default_fonts independently of monochrome_emoji_fonts; emoji-icon-font.ttf is the full monochrome fallback. Dependency assets unmodified here; no font file copied into this repository. |

## Arabic interface catalog

| Path | Contributor | Source | Licence | Review |
|---|---|---|---|---|
| `crates/ui-egui/locales/ar.toml` | @hussain-hz with OpenAI Codex (AI-assisted) | Original Arabic wording from FigCraft's English catalog and engine command labels; no proprietary localisation consulted | MIT OR Apache-2.0 | Draft; native-speaker review and maintainer approval pending |
