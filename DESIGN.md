# qSwitch design guide

Visual direction derived from [getartcraft.com](https://getartcraft.com/) (tokens and type extracted from the live site, December 2026). ArtCraft's look is a warm technical print sheet: paper-colored background, near-black ink, hairline 1px rules, a visible HUD/grid frame, square everything, oversized condensed display type, and tiny uppercase mono annotations. Use this as the aesthetic reference for qSwitch's GPUI window.

The Windows app icon is a graphite square with a gray outer border and a smaller blue square offset toward the lower right. Its editable source is `assets/icon.svg`; `assets/icon.ico` is embedded in the executable for Explorer and the taskbar.

## Core principles

1. **Warm paper, not pure white.** Light surfaces are a bone/off-white (`#f2f1ee`); dark is graphite (`#121316`), never generic `#000` or cool slate.
2. **Ink, not gray.** Text and borders derive from near-black `#101014` (or warm white in dark mode) at stepped opacities. Hierarchy comes from alpha, not extra hues.
3. **Hairlines and square corners.** Every border is 1px. No rounded corners, no shadows on surfaces, no gradients except the subtle radial scrim behind the hero. Structure is drawn with lines, ticks and rails, not cards with elevation.
4. **HUD frame language.** A centered `1280px` content frame with vertical `border-x` rails, full-bleed horizontal rules, `01 / Section` eyebrow bars, and small registration ticks at frame corners. It reads like a drawing sheet or instrument panel.
5. **Editorial type contrast.** Big, medium-weight, slightly stretched ``Archivo`` headlines with tight tracking; 17–18px ``Inter`` body copy in muted ink; rare ``Instrument Serif`` italic words for warmth; all metadata/controls in tiny, wide-tracked uppercase ``Geist Mono``.
6. **One accent per subject.** A single blue (`#2d81ff`) marks selection/focus, while each app/tool gets its own `--app` hue used for its index chip, hover rule and accent words. Everything else stays paper + ink.
7. **Motion is mechanical and quiet.** Hover states are immediate color inversions, dialogs fade in `160ms` ease-in-out, and there is no bounce or spring. Respect reduced motion.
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
| `danger` | `#b3261e` | `#ff6259` | Errors, destructive text and fills |
| `on-danger` | `#ffffff` | `#101014` | Text/icons on `danger` fills |

Rules:
- Selection: `accent` background, `#fff` text.
- Focus: `2px solid accent-ink` ring drawn as a spread shadow with zero blur (never remove focus rings; it must not shift layout).
- Hover inversion: background becomes `invert-bg`, text/icon becomes `invert-fg`.
- Status bar / chrome stay opaque `bg` with `1px line` rules; no blur or translucency is required.
- Dark mode defaults to the OS theme via `Theme::from_window` in `src/ui.rs`; the titlebar sun/moon button toggles light/dark for the current session.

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

Use these sparingly: an index chip fill (`--app` background with `#000` text), the avatar placeholder, the row hover rule and hover title color. Do not tint whole panels. qSwitch assigns `--app` by profile index from a six-hue cycle: blue, red-orange, violet, amber, crimson, lime.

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

**Native GPUI note:** the fonts are bundled as static TTFs in `assets/fonts/` (`Archivo` Medium/SemiBold/Bold, `Inter` Regular/Medium/SemiBold, `InstrumentSerif-Italic`, `GeistMono` Medium/SemiBold; all SIL OFL 1.1, see `LICENSES/FONTS-OFL-1.1.txt`) and registered at startup with `cx.text_system().add_fonts` in `ui::open`. If registration fails, degrade to `Segoe UI` / `Georgia` / `Consolas`. Do not substitute a rounded UI font. GPUI 0.3 has no letter-spacing property, so HUD tracking comes from uppercase + weight rather than CSS `letter-spacing`.

## Layout and frame

- Content max width `1280px`, centered, with `1px` vertical `line` borders on the left/right (the frame is visible on desktop).
- Gutter padding: `24px` (`px-6`) on small, `40px` (`px-10`) from md.
- qSwitch's `48px` title strip is a full-width bar with bottom `1px line` border: left-aligned logo mark (`18px` outlined square with an `8px` accent-blue square in the bottom-right), `Archivo` `qSwitch` wordmark, a hairline divider, the `RIOT ACCOUNT PROFILES` HUD label, and the saved count (`03 SAVED`) before the three `48×48px` window controls. Window controls are cells separated by `1px line` borders; Close inverts to `danger`/`on-danger` on hover.
- The centered content frame holds a `32px` eyebrow bar with bottom `1px line` border: `01 / PROFILES` on the left and a factual mono caption (`03 SAVED · v0.3.0`) on the right. Section numbers and captions use `faint`; the version comes from `CARGO_PKG_VERSION`.
- Full-bleed horizontal `1px line` rules separate sections. At the frame's top corners, registration **ticks** (`11×11px`, drawn by `1×11px` and `11×1px` lines in `line-strong`) sit flush over the rails.
- Vertical rhythm is generous: hero padding `32px` top / `24px` bottom / `40px` horizontal; list rows `18px` vertical padding with `1px line` dividers; grid gaps are `1px` because borders serve as separators. Cards sit flush in a bordered grid rather than floating.
- Hit targets: buttons and window controls are `48px` tall; rows wrap actions onto another line on narrow windows.
- Radii: `0` everywhere.

## Components

### Buttons
- **Primary**: `invert-bg` fill, `invert-fg` text, no border, square. Mono semibold uppercase `11px`, icon `16px` stroke glyph, gap `8px`, height `48px`, horizontal padding `24px`. Hover: `opacity 0.85`. Disabled: `opacity 0.42`, not focusable, and labeled "Unavailable while another action is active." for assistive tech.
- **Secondary / outline**: `bg` fill, `1px line-strong` border, `ink` text. Hover: becomes `invert-bg`/`invert-fg`.
- **Game launch buttons**: filled with each game's logo color — brightened League of Legends logo blue `#2ea5fa` for **LAUNCH LEAGUE** and VALORANT logo red `#ff4655` for **LAUNCH VALORANT** — both with `#101014` text/icon (over 5:1 contrast), square, `48px` tall, hover `opacity 0.85`, disabled `opacity 0.42`. These brand fills are used only for their respective launch buttons.
- **Danger outline** (row Delete): `bg` fill, `danger` border and text, trash icon. Hover: `danger` fill with `on-danger` text/icon.
- **Danger** (confirm dialogs): `danger` fill with `on-danger` text/icon, used for destructive confirmation actions.
- **Destructive** actions: deleting a profile, overwriting an existing profile, and preparing a new account (clearing the active login) all require a confirmation dialog whose primary button uses an action-specific label (`DELETE PROFILE`, `OVERWRITE ACCOUNT`, `PREPARE NEW ACCOUNT`).
- Focus on every enabled button is a `2px accent-ink` ring with no layout shift; Enter and Space activate focused buttons.

### HUD labels, chips and metadata
- **HUD label**: mono `11px` medium/semibold uppercase, `muted` or `faint`; used for titlebar metadata, eyebrow bars, field labels, row metadata and status labels. GPUI does not expose CSS letter-spacing; uppercase + weight carries the HUD voice.
- **Index chip**: `--app` fill, black semibold mono label, `24px` tall, `padding 0 8px` (e.g. `01`, `02`).
- **Status bar**: full-width strip separated by a top `1px line` border, `40px` horizontal padding. A `8px` square precedes a HUD state label (`READY`, `BUSY`, `ERROR`) and a single Inter `13px` message. Errors use `danger` for square, label and message; busy uses `accent-ink` for square/label and `muted` for the message; ready is `muted`. It carries the `Status` role and exposes the message as its accessible label, so state changes are announced.

### Profile/list items (qSwitch adaptation)
- Frame the list inside the bordered `1280px` rail; each profile is a full-width row divided by a `1px line`, background `bg`.
- Row content: `24px` `--app` index chip, `52px` square avatar (cached League icon, or a `--app` placeholder with the index number), then the profile name in `26px` Archivo semibold with a `LEAGUE LVL 472` HUD label in `muted` beneath it when the profile has a recorded League level (no metadata line when the profile has never started League), and a right-aligned action cluster: `LAUNCH LEAGUE` (primary invert), `LAUNCH VALORANT` (outline), `DELETE` (danger outline). Each launch/delete button has a `play`/`trash` stroke icon and an accessible label naming the profile.
- Hover: row background switches to `bg-sunken`, the top edge reveals a `2px` `--app` rule, and the profile name picks up `--app-ink`. No lift or scale.
- Header area: `38px` Archivo semibold "Profiles. One *switch*." with "switch" in `46px` Instrument Serif italic, an Inter `16px` lead in `muted`, then primary **ADD ACCOUNT** (`plus` icon). The saved count also appears in the eyebrow bar and title strip.
- Empty state: centered `bg-raised` bordered box (`max-width 520px`, `32px` padding), eyebrow `00 / ACCOUNTS`, heading "No accounts saved." in Archivo `30px`, one Inter `15px` sentence in `muted`, and a primary **ADD ACCOUNT** button.

### Inputs and dialogs
- Inputs: square, `bg-sunken` fill, `1px line` border, `15px` Inter with `24px` line height, `10px 12px` inner padding; focus switches border to `accent-ink` and adds the `2px accent-ink` ring; placeholder in `faint`. Labels are HUD mono above the field. Invalid account names show a `danger` inline message directly under the input as well as in the status bar; the error clears when the user edits the field.
- Dialogs: `bg-raised` square panel, `1px line-strong` border, no rounded corners, `max-width 480px` (`760px` for the League queue picker), centered over a dark scrim covering the content area (`black` at `55%` in dark mode, `32%` in light). The action buttons behind the scrim are disabled while a dialog is open. The panel has a `32px` header bar (`NN / STEP` on the left, `qSWITCH · LOCAL` on the right) with bottom `1px line`, a padding-24 body with `26px` Archivo semibold title, Inter `15px` `muted` body and optional field, then a footer with top `1px line` and right-aligned wrapped mono buttons. On open, focus moves into the dialog (primary action, or the name input on the Name step); Escape, Cancel and scrim clicks close it; focus returns to the trigger/root. The panel fades in over `160ms` ease-in-out (skipped under reduced motion).
- Step dialogs use `02 / ADD ACCOUNT`, `02 / ADD ACCOUNT · SIGN IN`, `02 / ADD ACCOUNT · NAME`, and confirmation dialogs use `02 / CONFIRM`. The Add flow's three actions are Cancel, `LOG INTO ANOTHER ACCOUNT` (danger outline), and `SAVE CURRENT LOGIN` (primary). The wider League queue picker uses `02 / LEAGUE QUEUE` with `SOLO/DUO`, `FLEX`, `ARAM`, and `ARENA` buttons (`--league` fill, play icon) and no Cancel button (click outside or press Escape to close), and stays dismissible while a game is running so CHANGE ACCOUNT can be cancelled. The footer's top row puts two 48px square icon-only role selectors (League role icons, primary then secondary) on the left, opposite the `SOLO/DUO`, `FLEX`, `ARAM`, and `ARENA` buttons; clicking a role square reveals all six role icons (`TOP`, `JUNGLE`, `MID`, `BOT`, `SUPPORT`, `FILL`) as 48px squares on a row below (selected role uses the blue icon and accent border). The bottom-left stack ends with the square `START THE QUEUE` checkbox row (`bg-sunken`, `1px line`, unchecked by default, checked inverts its box and shows a `check` icon) with CheckBox role and Enter/Space toggle; role squares are also keyboard-activatable.
- Menus/popovers: `bg-raised`, `1px line`, square, HUD mono items with hover invert.

### Update banner
- Only when a newer GitHub release exists: a full-width strip directly under the eyebrow bar (`bg-sunken`, bottom `1px line`, `40px` horizontal padding, `12px` vertical). An `8px` `accent-ink` square leads a flex text block with the HUD label `UPDATE AVAILABLE · vX.Y.Z` in `accent-ink` and one Inter `14px` `muted` sentence (`A newer qSwitch release is available. You are running vA.B.C.`).
- Right-aligned action cluster: primary **OPEN RELEASE** (`arrow-right` icon) and outline **LATER**. Both are disabled while a dialog or operation is active; the banner is non-modal and can be dismissed. It carries `Role::Banner` and an accessible label naming the version.

### Navigation / title strip
- qSwitch's `48px` strip: logo mark, `qSwitch` wordmark, hairline divider, `RIOT ACCOUNT PROFILES` HUD label, saved count (`NO ACCOUNTS SAVED` or `03 SAVED`), then full-height `48×48px` Minimize / Maximize-Restore / Close cells separated by `1px line` borders. The left area is the window drag region with native snap-layout hit testing; window buttons remain reachable by click, Enter and Space.

### Icons
- `16px` monochrome stroke icons drawn on GPUI canvas (`2px` stroke, round caps/joins) in `src/ui.rs`: plus, refresh, play, trash, check, arrow-right, close, minimize, maximize, restore. They inherit the parent text color, so hover/focus color changes apply automatically. No icon font or external icon dependency is bundled.

## Particle background

- `src/particles.rs` mounts a subtle interactive canvas layer inside `main`, behind the transparent `frame` and its content. It draws ~80 drifting dots in `t.accent` at `0.15–0.35` opacity (`1.2–2.8px` radius), wrapping at the edges. It must never sit above content or block clicks/focus.
- Cursor proximity (`~120px`, strength `500`, damping `2.4`) gently pushes particles away; they relax back to their base drift. Optional connecting lines under `100px` are off by default and cap the particle count at 120.
- Updates are timer-driven at `30 FPS` max with real-time `dt`, pause when the window is minimized or inactive, and are skipped when `App::reduce_motion` is set or the `particles::ENABLED` master switch is false (in which case no particle entity or frames exist). Keep per-frame work allocation-free and only notify the particle entity, never `Switcher`.

## Motion

- Hover inversions, status changes and row rule changes apply immediately; there are no interpolated hover transitions in the current GPUI build.
- Dialogs fade in with `opacity 0→1` over `160ms` ease-in-out using GPUI's `with_animation`. GPUI automatically renders a single static frame when reduced motion is enabled (`App::reduce_motion`), so the dialog still appears without animating.
- **Reduced motion**: honor Windows "Show animations" off; disable transforms and nonessential animation, keep only state changes. The particle layer is not created when reduced motion is enabled; test any new animation against a reduced-motion frame.
- Avoid: spring physics, overshoot, parallax, pulsing glow, skeleton shimmer, gradient text. Hover feedback is color/opacity only; no lifts.

## Imagery and illustration

- Product screenshots are framed flush at `16:10`, `1px line` below, on `bg-sunken`, with `cover` cropping. Hover zoom is `1.03` over `500ms`.
- Profile avatars are square (`52px`) and bordered with a `1px line`; real League summoner icons are cached and cover-cropped, with a square `--app`-filled index placeholder when unavailable. No circular avatars.
- Decorative story is minimal: flat geometric logo mark in accent blue (`#4e7bfb`), registration ticks, hairline grid, optional snow/scanline effect only where it earns its place. No stock photos, no glassmorphism cards.

## Voice and copy

- Plain, confident, technical. Short declarative sentences, no exclamation marks, no marketing fluff.
- Sentence case for headings and body; UPPERCASE only in HUD labels/buttons/chips.
- Labels are concrete and match what happens: "Add account", "Save current login", "Log into another account", "Prepare new account", "Delete profile", "Launch League", "Launch Valorant", and action-specific confirmation buttons like "DELETE PROFILE" / "OVERWRITE ACCOUNT". Captions are factual mono metadata (`03 SAVED · v0.3.0`, `LEAGUE LVL 472`); don't invent timestamps, levels or statuses for accounts without recorded data.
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

`Theme` and `APP_HUES` in `src/ui.rs` are the single source of truth for these tokens; add or change semantic colors there instead of inline hex values.

```rust
// Light theme (dark value after //)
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
OnDanger    = 0xffffff    // dark 0x101014
LeagueBlue  = 0x2ea5fa    // brightened League logo blue, launch button fill
ValorantRed = 0xff4655    // VALORANT logo red, launch button fill
BrandInk    = 0x101014    // text/icon on game launch buttons
Radius      = 0
Border      = 1px Line / LineStrong
```

Fonts are declared in `register_fonts` / `font_display`, `font_body`, `font_editorial` and `font_mono` in `src/ui.rs`. Focus rings use `focus_ring(color)` (2px spread shadow) so focusing never changes layout.
