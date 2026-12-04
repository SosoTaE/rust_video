# Fonts

**The only bundled fonts are FiraGO and Caveat**, both under the SIL Open Font License 1.1
(redistribution allowed):

- `FiraGO-*.ttf` (text in `FiraGO-OFL.txt`) cover Georgian and are used by the learning-card template.
- `Caveat-Bold.ttf` (text in `Caveat-OFL.txt`) is a static instance, at weight 700, of the Caveat
  variable font from Google Fonts, made with fontTools' instancer. It is the chalk handwriting of
  the chalkboard template.

Every other font is resolved at runtime
(`src/fonts.rs`). It searches these places, in order:

1. `assets/fonts/` (drop a `.ttf`/`.otf` here to override or to make a render reproducible)
2. `%WINDIR%\Fonts` and `%LOCALAPPDATA%\Microsoft\Windows\Fonts` (Windows)
3. `/usr/share/fonts`, `/usr/local/share/fonts`, `~/.fonts`, `~/.local/share/fonts`, plus `fc-match` (Linux)
4. `/System/Library/Fonts`, `/Library/Fonts` (macOS)

Each style lists candidate filenames per role (heading/body/accent). The first one that exists
is used, then the global fallbacks `segoeui.ttf, arial.ttf, DejaVuSans.ttf, LiberationSans-Regular.ttf,
NotoSans-Regular.ttf`. The render warns when a style falls through to a fallback.

## Fonts used by the shipped renders (Windows 11 system fonts)

These fonts ship with Windows and Microsoft Office. They are licensed to the machine's owner under the
Windows/Office EULA, and we use them **only to rasterise text into our own frames**. That is ordinary
use of an installed font. We do not redistribute the font files. If you bundle any of them into
`assets/fonts/`, you need your own redistribution rights.

| Style | Heading | Body | Accent | Foundry |
|---|---|---|---|---|
| minimal_clean | Segoe UI Light (`segoeuil.ttf`) | Segoe UI (`segoeui.ttf`) | Segoe UI Semibold (`seguisb.ttf`) | Microsoft |
| kinetic_typography | Segoe UI Black (`seguibl.ttf`) | Segoe UI Bold (`segoeuib.ttf`) | Segoe UI Black | Microsoft |
| neon_synthwave | Tw Cen MT Condensed Extra Bold (`TCCEB.TTF`) | Tw Cen MT Condensed (`TCM_____.TTF`) | Agency FB Bold (`AGENCYB.TTF`) | Monotype (Office) |
| corporate_professional | Calibri Bold (`calibrib.ttf`) | Calibri (`calibri.ttf`) | Calibri Bold | Microsoft |
| retro_vhs | OCR A Extended (`OCRAEXT.TTF`) | Consolas (`consola.ttf`) | Consolas Bold (`consolab.ttf`) | Monotype (Office) / Microsoft |
| brutalist | Impact (`impact.ttf`) | Courier New Bold (`courbd.ttf`) | Courier New Bold | Monotype |
| glassmorphism | Century Gothic Bold (`GOTHICB.TTF`) | Century Gothic (`GOTHIC.TTF`) | Century Gothic Bold | Monotype (Office) |
| hand_drawn | Ink Free (`Inkfree.ttf`) | Segoe Print (`segoepr.ttf`) | Segoe Print Bold (`segoeprb.ttf`) | Microsoft |
| luxury | Bodoni MT (`BOD_R.TTF`) | Garamond (`GARA.TTF`) | Copperplate Gothic Light (`COPRGTL.TTF`) | Monotype (Office) |
| playful_bouncy | Cooper Black (`COOPBL.TTF`) | Arial Rounded MT Bold (`ARLRDBD.TTF`) | Arial Rounded MT Bold | Monotype (Office) |

## Open-licensed fallbacks (Linux / no Office)

The style files list these as second and third candidates, so the engine still renders on a stock Linux box.
All of them can be redistributed if you want to bundle them into `assets/fonts/`:

| Font | License |
|---|---|
| DejaVu Sans / Sans Mono / Serif / Condensed | Bitstream Vera license + public-domain changes (DejaVu) |
| Liberation Sans / Mono | SIL Open Font License 1.1 |
| Carlito (metric clone of Calibri) | SIL Open Font License 1.1 |
| URW Gothic (Century Gothic look-alike) | AGPL with font exception / GPL (URW base35) |
| Anton | SIL Open Font License 1.1 |
| Noto Sans | SIL Open Font License 1.1 |

The renders will look different with the fallbacks, especially luxury, synthwave and hand_drawn,
whose character comes from their display faces.
