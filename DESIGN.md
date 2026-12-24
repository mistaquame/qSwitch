# qSwitch design guide

Visual direction derived from [getartcraft.com](https://getartcraft.com/) (tokens and type extracted from the live site, December 2026). ArtCraft's look is a warm technical print sheet: paper-colored background, near-black ink, hairline 1px rules, a visible HUD/grid frame, square everything, oversized condensed display type, and tiny uppercase mono annotations. Use this as the aesthetic reference for qSwitch's GPUI window.

## Core principles

1. **Warm paper, not pure white.** Light surfaces are a bone/off-white (`#f2f1ee`); dark is graphite (`#121316`), never generic `#000` or cool slate.
2. **Ink, not gray.** Text and borders derive from near-black `#101014` (or warm white in dark mode) at stepped opacities. Hierarchy comes from alpha, not extra hues.
3. **Hairlines and square corners.** Every border is 1px. No rounded corners, no shadows on surfaces, no gradients except the subtle radial scrim behind the hero. Structure is drawn with lines, ticks and rails, not cards with elevation.
4. **HUD frame language.** A centered `1280px` content frame with vertical `border-x` rails, full-bleed horizontal rules, sticky `01 / Section` eyebrow bars, and small registration ticks at frame corners. It reads like a drawing sheet or instrument panel.
5. **Editorial type contrast.** Big, medium-weight, slightly stretched ``Archivo`` headlines with tight tracking; 17–18px ``Inter`` body copy in muted ink; rare ``Instrument Serif`` italic words for warmth; all metadata/controls in tiny, wide-tracked uppercase ``Geist Mono``.
6. **One accent per subject.** A single blue (`#2d81ff`) marks selection/focus, while each app/tool gets its own `--app` hue used for its index chip, hover rule and accent words. Everything else stays paper + ink.
7. **Motion is mechanical and quiet.** Hover states are instantaneous color inversions (120–150 ms), lifts/zooms are 300–500 ms ease-out, and there is no bounce or spring. Respect reduced motion.
8. **Both themes are first-class.** Light is the default brand impression; dark is an exact token swap that preserves contrast and accent legibility.

## Color tokens

Use these exact values. `rgba()` equivalents are fine in GPUI; preserve alpha ratios.

| Token | Light (default) | Dark (`data-theme=dark`) | Use |
|---|---|---|---|
| `bg` | `#f2f1ee` | `#121316` | Window/page background |
| `bg-raised` | `#faf9f7` | `#101014` | Menus, dialogs, raised surfaces |
| `bg-sunken` | `#e9e8e4` | `#060607` | Badges, tracks, inset panels |
| `ink` | `#101014` | `#f2f1ee` | Primary text |
| `ink-strong` | `#000000` | `#ffffff` | Headlines, max-contrast text |
| `muted` | `#1010149e` (~62%) | `#f2f1ee99` (~60%) | Body copy, secondary labels |
| `faint` | `#1010146b` (~42%) | `#f2f1ee61` (~38%) | Metadata, section numbers, tertiary labels |
| `line` | `#10101429` (~16%) | `#f2f1ee26` (~15%) | Default 1px borders/dividers |
| `line-strong` | `#10101466` (~40%) | `#f2f1ee66` (~40%) | Frame lines, ticks, outline button border |
| `accent` | `#2d81ff` | `#2d81ff` | Text selection, active highlights |
| `accent-ink` | `#1659c4` | `#74aaff` | Accent text/icons, focus outline on light/dark |
| `invert-bg` | `#101014` | `#ffffff` | Filled buttons, active nav item, hover inversion |
| `invert-fg` | `#f2f1ee` | `#0b0b0c` | Text on `invert-bg` |
| `danger` | `#b3261e` | `#ff6259` | Errors and destructive text |

Rules:
- Selection: `accent` background, `#fff` text.
- Focus: `2px solid accent-ink` outline, `2px` offset (never remove focus rings).
- Hover inversion: background becomes `invert-bg`, text/icon becomes `invert-fg`; transition `background-color`/`color` `120ms linear`.
- Status bar / chrome may use `bg` at ~95% opacity with backdrop blur (`sm`).
- Dark mode should swap automatically with the OS theme; a manual Sun/Moon toggle that persists is optional.

### Accent hues (per-profile / per-app)

Each entity gets one hue family (`--app` for fills, index chips and rules; a darker `--app-ink` for text on paper, lighter `--app-ink` in dark mode). The site's palette:

| Name | `--app` | `--app-ink` light | `--app-ink` dark |
|---|---|---|---|
| blue | `#2f7bf5` | `#1a5bc4` | `#7fb0ff` |
| red-orange | `#e8573f` | `#b83a24` | `#ff8a70` |
| violet | `#8b5cf6` | `#6a3fd6` | `#b69cff` |
| amber | `#f2a516` | `#8a5800` | `#ffc14d` |
| crimson | `#e8204f` | `#b70228` | `#f23a62` |
| magenta | `#e0368f` | `#b0206c` | `#ff7ab8` |
| yellow | `#dac604` | `#706500` | `#e8d84a` |
| lime | `#7bb51c` | `#457008` | — |
| mint | `#02da96` | `#017a54` | — |
| copper | `#c2672b` | `#9c4a15` | — |
| teal | `#178a9c` | `#0e6674` | — |
| indigo | `#4c6ef5` | `#253e99` | — |
| cyan | `#14a9c4` | `#0b6f82` | — |
| orange | `#f26b1d` | `#ad4306` | — |
| sky | `#14a3c7` | `#09596d` | — |
| purple | `#a84ec7` | `#6e2285` | — |
| green | `#1f9d55` | `#136938` | — |
| periwinkle | `#4e7bfb` | `#1659c4` | — |

Use these sparingly: an index chip fill (`--app` background with `#000` text), one word in a title, the hover rule, and a status badge. Do not tint whole panels.

## Typography

| Role | Family | Treatment |
|---|---|---|
| Display / headings | **Archivo** (fallback system-ui, sans-serif) | `.font-display` = weight `620`, stretch `118%`; large headings weight `500`, tracking `-0.02em` to `-0.035em`, line-height `1.02–1.05`. Hero wordmark: weight `750`, stretch `125%`, tight tracking. |
| Body | **Inter** (fallback system-ui) | 16–18px, line-height `1.6–1.625` (`leading-relaxed`), color `muted`; lead paragraphs 18px. `text-balance` for short headings/lead-ins. |
| Editorial accent | **Instrument Serif** | Italic, weight `400`, used for 1–3 words only (e.g. "AI *images and video*"). Never for controls. |
| HUD / mono | **Geist Mono** (fallback ui-monospace, Consolas) | `.hud-label`: 11px (`0.6875rem`), weight `500`, uppercase, letter-spacing `0.15em`. Body copy never mono except values/paths. |

Scale observed on the site:
- Hero h1: 30px → 36px (`text-3xl sm:text-4xl`), font-medium, tracking `-0.03em`.
- Section h2: 36px → 48px → 60px (`text-4xl sm:text-5xl md:text-6xl`), tracking `-0.035em`, max-width ~`48rem`.
- Card/app h3: 30px, font-medium, tracking `-0.03em`; principle cards 24px, tracking `-0.02em`.
- Eyebrow: `11px` mono uppercase `0.15em`.
- Chips/badges: `10px` mono uppercase tracking `0.1em`.
- Buttons: `11px` mono **bold** uppercase tracking `0.12em`.
- Footer/nav: `11px` mono uppercase `0.15em`.

**Native GPUI note:** bundle `Archivo` (variable width axis preferred), `Inter`, `Instrument Serif` Italic and `Geist Mono` as app assets (all SIL OFL / open fonts via Google Fonts and Vercel); if bundling is skipped, degrade in that order to `Segoe UI` / `Consolas`. Do not substitute a rounded UI font.

## Layout and frame

- Content max width `1280px`, centered, with `1px` vertical `line` borders on the left/right (the frame is visible on desktop).
- Gutter padding: `24px` (`px-6`) on small, `40px` (`px-10`) from md.
- Top navigation is a `48px` (`min-h-12`) sticky bar with bottom `1px line` border; items are full-height cells separated by `1px line` borders, labels in HUD mono. Active item is inverted (`invert-bg`/`invert-fg`); hover turns text from `muted` to `ink` or inverts the inner span.
- Sections begin with a sticky eyebrow bar (`top: 48px`) with top/bottom `line` borders, `bg` at ~60% + blur: `NN / Title` left, a short factual caption right (hidden on small screens). Section numbers are `faint`.
- Full-bleed horizontal `1px line` rules separate sections. At frame corners/column edges place `11×11px` registration **ticks** drawn by a `1×11px` and `11×1px` line in `line-strong`.
- Vertical rhythm is generous: section padding `56px` mobile, `80px` desktop; grid gaps are `1px` because borders serve as separators. Cards sit flush in a bordered grid rather than floating.
- Hit targets: primary buttons `48px` tall; icon buttons `48×48px`; small inline buttons `py-8px px-16px`.
- Radii: `0` everywhere.

## Components

### Buttons
- **Primary**: `invert-bg` fill, `invert-fg` text, no border, square. Mono bold uppercase `11px`, tracking `0.12em`, icon 16px Lucide-style stroke icon, gap `8px`, height `48px`, horizontal padding `24px`. Hover: `opacity 0.8` (150ms). Press: slightly lower opacity, no scale bounce.
- **Secondary / outline**: `bg` fill, `1px line-strong` border, `ink` text. Hover: becomes `invert-bg`/`invert-fg`, border goes transparent.
- **Small/utility**: same typography, `padding 8px 16px`, no fixed height.
- **Ghost**: mono HUD label in `muted`; hover `ink` or invert span. No rounded pills, no gradient buttons.
- **Destructive** ("Prepare for new account", "Delete profile"): keep the same square mono button shape; use `danger` for destructive hover/text or a bordered outline button with `danger` text; primary destructive can use the `invert-bg` button with danger-colored icon. Confirm dialogs are mandatory.

### HUD labels, chips and metadata
- **HUD label**: mono 11px uppercase 0.15em, `muted` or `faint`; used for nav, eyebrow captions, metadata, status labels.
- **Chip/badge**: square, `1px line` border, `bg-sunken` fill, `px 6px py 1px`, mono 10px medium uppercase tracking `0.1em`. Neutral chips use `muted`; app/status chips use `--app-ink`.
- **Index chip**: `--app` fill, black bold mono label, `px 8px py 4px` (e.g. `01`, `02`).
- **Status line**: one line of text, optionally prefixed by a tiny colored square or dot (no rounded glow). Errors use `danger`; busy state uses `muted` with the active tool's accent.

### Profile/list items (qSwitch adaptation)
- Frame the list inside the bordered `1280px` rail; each profile is a row or square tile divided by `1px line`, background `bg`.
- Row header: small mono index (`01`, `02`, ...) in `--app-ink` (assign a hue per profile), profile name in `30px` Archivo medium tracking `-0.03em`, last-saved metadata in HUD label `faint`.
- Actions (League, Valorant launch) are compact square mono buttons (primary invert for the default/last-used product, outline for the other). Delete is a ghost/danger text button.
- Hover: top edge reveals a `2px` accent rule (`--app`) scaling in from the left (`300ms`); title may pick up the `--app-ink` word treatment; avoid lift unless subtle (`-2px` max).
- Header area: large Archivo title like "Profiles. One *switch*." (serif italic accent word optional), short Inter lead in `muted`, then primary actions **Add profile** (primary) and **Prepare for new account** (outline), plus status HUD label.
- Empty state: central bordered box, eyebrow `00 / Profiles`, heading "No profiles yet.", one sentence in Inter `muted`, primary **Add profile** button.

### Inputs and dialogs
- Inputs: square, `bg` or `bg-sunken` fill, `1px line` border, `12–14px` Inter; focus switches border to `line-strong` plus `2px accent-ink` outline offset `2px`; placeholder in `faint`. Labels are HUD mono above the field.
- Dialogs: `bg-raised` square panel, `1px line` border, no rounded corners, max-width ~`28rem`; title in 24–30px Archivo medium; body Inter `muted`; action row right-aligned with square mono buttons. No drop shadow is required; if GPUI needs separation, use a `1px line-strong` border and a subtle dark scrim (`#00000040`).
- Menus/popovers: `bg-raised`, `1px line`, square, HUD mono items with hover invert.

### Navigation / title strip
- A `48px` strip is enough for qSwitch: left-aligned logo mark + wordmark cell, centered/right HUD links or status, right-most primary "Add profile" as full-height invert button if appropriate. Keep 1px cell separators.

### Icons
- Lucide line icons, `2px` stroke, round caps/joins, `16px` in buttons, `20px` in headers/feature tiles. Flat, monochrome (`currentColor`).

## Motion

- Color hover/inversion: `120–150ms linear`/`ease`.
- Button opacity hover: `150ms`; press: instant.
- Card/app top rule: `scale-x 0→1`, `300ms ease-out`.
- Card icon lift `-4px` + image zoom `1.03`: `300–500ms ease-out`.
- Wordmark/hero: letters can fade/assemble on launch (opacity + small translate/blur), ~600–900ms total, staggered; never block interaction.
- Section reveals: subtle opacity/`translateY(12px)` on scroll, `~400–500ms`, once. In a desktop app this is optional; prefer none or a single window-content fade on launch.
- **Reduced motion**: honor Windows "Show animations" off / `prefers-reduced-motion`: disable transforms and nonessential animation, keep only state changes.
- Avoid: spring physics, overshoot, parallax, pulsing glow, skeleton shimmer, gradient text.

## Imagery and illustration

- Product screenshots are framed flush at `16:10`, `1px line` below, on `bg-sunken`, with `cover` cropping. Hover zoom is `1.03` over `500ms`.
- App icons are square 3D-ish rendered tiles with transparent backgrounds sitting half-over the image/body border (`-mt-9`), with a soft dark drop shadow; no circular avatars.
- Decorative story is minimal: flat geometric logo mark in accent blue (`#4e7bfb`), registration ticks, hairline grid, optional snow/scanline effect only where it earns its place. No stock photos, no glassmorphism cards.

## Voice and copy

- Plain, confident, technical. Short declarative sentences, no exclamation marks, no marketing fluff.
- Sentence case for headings and body; UPPERCASE only in HUD labels/buttons/chips.
- Labels are concrete: "Add profile", "Prepare for new account", "Delete profile", "Launch League", "Launch Valorant". Captions can be factual mono metadata (`LEAGUE · LIVE`, `VALORANT · LIVE`, `SAVED 2 MIN AGO`).
- Keep error text specific and actionable in `danger`, never vague ("Riot Client is running — close it and try again").

## Anti-patterns (do not ship)

- Rounded corners (`rounded-lg`, pills), glossy gradients, glassy frosted cards, neon glows, large drop shadows on cards.
- Cool blue-gray or pure white backgrounds; extra decorative colors outside the accent/app-hue system.
- Mixed fonts beyond Archivo / Inter / Instrument Serif / Geist Mono.
- All-caps paragraphs, letter-spaced body copy, center-aligned long text.
- Bouncy/springy animations or motion that ignores reduced-motion.
- Icon-only primary actions without tooltips/labels; destructive actions without confirmation.
- Removing focus outlines or relying on color alone for busy/error state.

## Quick token sheet for GPUI

```rust
// Light theme (dark swap in parentheses)
Bg          = 0xf2f1ee    // dark 0x121316
BgRaised    = 0xfaf9f7    // dark 0x101014
BgSunken    = 0xe9e8e4    // dark 0x060607
Ink         = 0x101014    // dark 0xf2f1ee
InkStrong   = 0x000000    // dark 0xffffff
Muted       = ink @ 62%   // dark ink @ 60%
Faint       = ink @ 42%   // dark ink @ 38%
Line        = ink @ 16%   // dark ink @ 15%
LineStrong  = ink @ 40%   // dark ink @ 40%
Accent      = 0x2d81ff    // same both themes
AccentInk   = 0x1659c4    // dark 0x74aaff
InvertBg    = 0x101014    // dark 0xffffff
InvertFg    = 0xf2f1ee    // dark 0x0b0b0c
Danger      = 0xb3261e    // dark 0xff6259
Radius      = 0
Border      = 1px Line / LineStrong
```
