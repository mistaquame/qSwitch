# qSwitch design guide

Visual direction derived from [getartcraft.com](https://getartcraft.com/) (tokens and type extracted from the live site, December 2026). ArtCraft's look is a warm technical print sheet: paper-colored background, near-black ink, hairline 1px rules, a visible HUD/grid frame, square everything, oversized condensed display type, and tiny uppercase mono annotations. Use this as the aesthetic reference for qSwitch's GPUI window.

The app icon uses the selected q Mark prototype: a warm off-white square ring with a blue diagonal tail on graphite. The original artwork is `assets/icon.png`; `assets/icon.svg` wraps that raster source. `assets/icon.ico` embeds 16, 20, 24, 32, 40, 48, 64, 96, 128 and 256px versions for Explorer and the taskbar. The title strip embeds the same PNG at 24px.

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
| `presence-online` | `#3fbf6f` | `#3fbf6f` | Online friend presence dot |

Rules:
- Selection: `accent` background, `#fff` text.
- Focus: `2px solid accent-ink` ring drawn as a spread shadow with zero blur (never remove focus rings; it must not shift layout).
- Hover inversion: background becomes `invert-bg`, text/icon becomes `invert-fg`.
- Status bar / chrome stay opaque `bg` with `1px line` rules; no blur or translucency is required.
- qSwitch uses the OS theme until the titlebar sun/moon button is used. It saves the selected light or dark theme and restores it at startup.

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

- Startup window: centered `1280 x 760px`, giving profile details and action buttons room to share one row alongside favourites. Minimum size remains `720 x 640px`; narrower windows can wrap.

- Content max width `1280px`, centered, with `1px` vertical `line` borders on the left/right (the frame is visible on desktop).
- Gutter padding: `24px` (`px-6`) on small, `40px` (`px-10`) from md.
- qSwitch's `48px` title strip is a full-width bar with bottom `1px line` border: left-aligned 24px q Mark icon, `Archivo` `qSwitch` wordmark, a hairline divider, the `RIOT ACCOUNT PROFILES` HUD label, and the saved count (`03 SAVED`) before the three `48×48px` window controls. Window controls are cells separated by `1px line` borders; Close inverts to `danger`/`on-danger` on hover.
- The centered content frame holds a `32px` eyebrow bar with bottom `1px line` border: `01 / PROFILES` on the left and a factual mono caption (`SAME PLAYER · v0.3.0`) on the right. Section numbers and captions use `faint`; the version comes from `CARGO_PKG_VERSION`.
- Full-bleed horizontal `1px line` rules separate sections. At the frame's top corners, registration **ticks** (`11×11px`, drawn by `1×11px` and `11×1px` lines in `line-strong`) sit flush over the rails.
- Vertical rhythm is generous: hero padding `32px` top / `24px` bottom / `40px` horizontal; list rows `18px` vertical padding with `1px line` dividers; grid gaps are `1px` because borders serve as separators. Cards sit flush in a bordered grid rather than floating.
- Hit targets: buttons and window controls are `48px` tall; rows wrap actions onto another line on narrow windows.
- Radii: `0` everywhere.

## Components

### Buttons
- **Primary**: `invert-bg` fill, `invert-fg` text, no border, square. Mono semibold uppercase `11px`, icon `16px` stroke glyph, gap `8px`, height `48px`, horizontal padding `24px`. Hover: `opacity 0.85`. Disabled: `opacity 0.42`, not focusable, and labeled "Unavailable while another action is active." for assistive tech.
- **Secondary / outline**: `bg` fill, `1px line-strong` border, `ink` text. Hover: becomes `invert-bg`/`invert-fg`.
- **Game launch buttons**: filled with each game's logo color — brightened League of Legends logo blue `#2ea5fa` for **LEAGUE**, Teamfight Tactics yellow `#dac604` for **TFT**, and VALORANT logo red `#ff4655` for **VALORANT** — all with `#101014` text/icon (over 5:1 contrast), square, `48px` tall, hover `opacity 0.85`, disabled `opacity 0.42`. These brand fills are used only for their respective launch buttons.
- **Danger outline** (row Delete): `bg` fill, `danger` border and text, trash icon. Hover: `danger` fill with `on-danger` text/icon.
- **Danger** (confirm dialogs): `danger` fill with `on-danger` text/icon, used for destructive confirmation actions.
- **Destructive** actions: deleting a profile, overwriting an existing profile, and preparing a new account (clearing the active login) all require a confirmation dialog whose primary button uses an action-specific label (`DELETE PROFILE`, `OVERWRITE ACCOUNT`, `PREPARE NEW ACCOUNT`).
- Focus on every enabled button is a `2px accent-ink` ring with no layout shift; Enter and Space activate focused buttons.

### HUD labels, chips and metadata
- **HUD label**: mono `11px` medium/semibold uppercase, `muted` or `faint`; used for titlebar metadata, eyebrow bars, field labels, row metadata and status labels. GPUI does not expose CSS letter-spacing; uppercase + weight carries the HUD voice.
- **Index chip**: `--app` fill, black semibold mono label, `24px` tall, `padding 0 8px` (e.g. `01`, `02`).
- **Status bar**: full-width strip separated by a top `1px line` border, `40px` horizontal padding, `8px` vertical padding. Its left region carries the `Status` role and exposes the message as its accessible label: an `8px` square precedes a HUD state label (`READY`, `BUSY`, `ERROR`) and a single Inter `13px` message. Errors use `danger` for square, label and message; busy uses `accent-ink` for square/label and `muted` for the message; ready is `muted`. The right side holds the **Appear as offline** switch.
- **Appear as offline switch** (bottom-right of the status bar): `48px` tall bordered cell (`bg-sunken`, `1px line`) with a `20px` square checkbox and the mono semibold `11px` uppercase label `APPEAR AS OFFLINE`. Checked inverts the square (`invert-bg`/`invert-fg`) and shows a `check` icon; unchecked is `bg` with a `line-strong` border. It uses `Role::Switch`, `aria_label("Appear as offline")`, and `aria_toggled`; Enter/Space toggles it. Hover changes the border to `line-strong`; focus is the standard `2px accent-ink` ring without layout shift. While an operation or dialog is active it is disabled (`opacity 0.42`, not focusable, labeled unavailable).

### Profile/list items (qSwitch adaptation)
- Frame the list inside the bordered `1280px` rail; each profile is a full-width row divided by a `1px line`, background `bg`.
- Row content: `24px` `--app` index chip, `52px` square avatar (cached League icon, or a `--app` placeholder with the index number), then the profile name in `26px` Archivo semibold with a `LEAGUE LVL 472` HUD label in `muted` beneath it when the profile has a recorded League level (no metadata line when the profile has never started League), and a right-aligned action cluster: `LEAGUE`, `VALORANT`, `TFT`, `DELETE` (danger outline). Each launch/delete button has a `play`/`trash` stroke icon and an accessible label naming the profile.
- The active profile keeps its `--app` background tint and `2px` top rule, including on hover. Hover uses `bg-sunken` for inactive rows and `--app-ink` for the profile name.
- Header area: `38px` Archivo semibold "Profiles. One *switch*." with "switch" in `46px` Instrument Serif italic, an Inter `16px` lead in `muted`, then primary **ADD ACCOUNT** (`plus` icon). The saved count also appears in the eyebrow bar and title strip.
- Empty state: centered `bg-raised` bordered box (`max-width 520px`, `32px` padding), eyebrow `00 / ACCOUNTS`, heading "No accounts saved." in Archivo `30px`, one Inter `15px` sentence in `muted`, and a primary **ADD ACCOUNT** button.

- Profile name lines fill their text column. Names and Riot taglines keep their natural width, followed immediately by the optional note. The line stays single-line and clips at the column edge on narrow windows; avoid GPUI text truncation here, which can retain an ellipsis from a narrow sizing probe.

### Favourites column

- Each favourite has a 32px square summoner icon before its name, with presence conveyed by the row background. Read IDs from Riot roster/League presence; load public icon images off-thread using the existing downloader/cache. Persist known icons across restarts: source-account/name mappings in `Avatars/friends.txt`, shared bounded PNGs in `Avatars/images/<id>.png`; restore them off-thread during startup before launches become available. Merge mapping writes atomically across concurrent image downloads. Retain them in memory across account switches; ambiguous names and missing IDs use a neutral initial placeholder. Icon failures never block chat or launching. When launching/resuming a tracked League client, request `/lol-chat/v1/friends` only if that source account has favourites without loaded icons. Read icon IDs for those names even when friends are offline, retry at most every 5 seconds until resolved, then stop querying. Fill their icons after tracking ends, using the existing background image loader. Accounts with complete icons make no friend-icon API requests. Failed image downloads can retry later.

- A favourite advertising an open League party gets a compact play button immediately before the square remove button, on the same row as its name and source account. Its only visible content is the play icon and the lobby type: Duo, Flex, ARAM, Arena, Normal or Swift (Lobby for an unknown mode). Both actions stay 48px tall and cannot shrink; the join button uses the existing League fill with 8px horizontal padding. Its accessible label/description still names the join action, friend and launch account. Queue-type changes update the label live. Join remains gated by a ready roster, an unambiguous friend and an existing source profile.

- The Add to favourites dialog's top header shows `ACTIVE: gameName#tagLine` on the right, using the selected profile name (or `ACTIVE: None` when no profile is selected), in place of `CHANGE PENDING`.
- A fixed `260px` column on the right of the content frame, separated from the profile list by a `1px line` left border. It is always visible while profiles are listed and never scrolls the page with them: its own body scrolls.
- Header: `32px` bar with bottom `1px line` and `20px` horizontal padding — eyebrow `02 / FAVOURITES` (`02` and `/` in `faint`, the word in `muted`) on the left, the favourite count as a HUD label in `faint` on the right.
- Under the header, a full-width outline **ADD TO FAVOURITES** button (`plus` icon, `48px` tall) with `20px` padding around it.
- Favourite rows use subtle status backgrounds instead of dots: online green (`presence-online`), offline red (`danger`), at 12% opacity in dark mode / 8% in light mode. Unavailable status keeps the neutral background. Only an unambiguous friend in the ready roster of the selected source account gets a tint; legacy source-less favourites use the selected account. Other accounts, missing friends, stale/failed rosters stay neutral. When a tracked launch of the same active account ends the chat session, the last ready roster keeps the row tint until the fresh roster becomes ready or fails. Accessible row labels name the status; picker dots remain unchanged.
- Rows: `20px` horizontal and `10px` vertical padding, bottom `1px line` divider, a 32px summoner icon before the friend name and a subtle status background, the friend name in Inter `14px` `ink` on the left with the profile it was favourited from in Inter `12px` `muted` directly beneath it, and a square outline remove button with the `close` icon on the right. Long names and profile names truncate before the button; no name wraps the row taller.
- The **ADD TO FAVOURITES** dialog (`03 / FAVOURITES`, `max-width 520px`) holds a `SEARCH` HUD label over the standard `Filter friends` input, then a bordered scrolling friend list (`max-height 320px`, `1px line` dividers). Each row is an `ADD` target with the same presence dot on the left, the Riot ID (`gameName#tagline`, or `gameName` when no tagline) in Inter `14px` `ink` in the middle, and the mono `10px` `faint` label `ADD` on the right; rows hover to `bg-sunken`. Online friends sort before offline, already-favourited names are hidden, and the footer has a single outline `CLOSE` button (`dialog_cancel_focus`). Clicking a row adds the friend by display name with the active profile as its source account, leaves the dialog open and focused on the search field, and the added row disappears from the list into the Favourites column. When the roster is connecting or failed, the dialog body states the status ("Connecting to Riot chat…" or "Friends unavailable…") and the empty list repeats it; an empty search result says "No friends left to add." Opening focuses the filter input; Escape, `CLOSE` and scrim clicks close it and return focus to the root.
- Empty state: a single Inter `13px`/`20px` `muted` sentence with `20px` padding — "No favourites yet. Add the friends you look for most."
- The column shares the row `line` borders and the frame's `0` radii; it uses no hue fills of its own.

### Inputs and dialogs

- The League picker is titled **League start options**, with header `02 / LEAGUE`. Beside **START THE QUEUE** on the second footer row it offers an outline **CLIENT ONLY** button (`48px`, play icon). This opens League without a lobby or matchmaking, including during CHANGE ACCOUNT, and ignores the **START THE QUEUE** checkbox. The body explains that choice; existing queue and role controls remain available.
- Inputs: square, `bg-sunken` fill, `1px line` border, `15px` Inter with `24px` line height, `10px 12px` inner padding; focus switches border to `accent-ink` and adds the `2px accent-ink` ring; placeholder in `faint`. Labels are HUD mono above the field. Invalid account names show a `danger` inline message directly under the input as well as in the status bar; the error clears when the user edits the field.
- Dialogs: `bg-raised` square panel, `1px line-strong` border, no rounded corners, `max-width 480px` (`760px` for the League queue picker, `520px` for the favourites picker), centered over a dark scrim covering the content area (`black` at `55%` in dark mode, `32%` in light). The action buttons behind the scrim are disabled while a dialog is open. The panel has a `32px` header bar (`NN / STEP` on the left, `CHANGE PENDING` on the right) with bottom `1px line`, a padding-24 body with `26px` Archivo semibold title, Inter `15px` `muted` body and optional field, then a footer with top `1px line` and right-aligned wrapped mono buttons. On open, focus moves into the dialog (primary action, or the name input on the Name step); Escape, Cancel and scrim clicks close it; focus returns to the trigger/root. The panel fades in over `160ms` ease-in-out (skipped under reduced motion).
- Step dialogs use `02 / ADD ACCOUNT`, `02 / ADD ACCOUNT · SIGN IN`, `02 / ADD ACCOUNT · NAME`, and confirmation dialogs use `02 / CONFIRM`. The Add flow's three actions are Cancel, `LOG INTO ANOTHER ACCOUNT` (danger outline), and `SAVE CURRENT LOGIN` (primary). The wider League queue picker uses `02 / LEAGUE` with `SOLO/DUO`, `FLEX`, `ARAM MAYHEM`, and `ARENA` buttons (`--league` fill, play icon) and no Cancel button (click outside or press Escape to close), and stays dismissible while a game is running so CHANGE ACCOUNT can be cancelled. The footer's top row puts two 48px square icon-only role selectors (League role icons, primary then secondary) on the left, opposite the `SOLO/DUO`, `FLEX`, `ARAM MAYHEM`, and `ARENA` buttons; clicking a role square reveals all six role icons (`TOP`, `JUNGLE`, `MID`, `BOT`, `SUPPORT`, `FILL`) as 48px squares on a row below (selected role uses the accent border). The footer has two rows when the role picker is closed: roles and queue buttons share the first 48px-high row without wrapping; the second 48px-high row places `START THE QUEUE` on the left and `CLIENT ONLY` on the right. The square `START THE QUEUE` checkbox (`bg-sunken`, `1px line`, unchecked by default, checked inverts its box and shows a `check` icon) with CheckBox role. League queue buttons, CLIENT ONLY, role selectors and the queue toggle are mouse-only, with no tab stops, keyboard activation or focus ring; opening this dialog focuses the root for Escape dismissal.
- Menus/popovers: `bg-raised`, `1px line`, square, HUD mono items with hover invert.
- The q Mark stays in the Windows notification area while qSwitch is open. Left-click brings the window forward. The icon is removed when qSwitch exits.
- **Tray menu** (right-click on the notification icon): owner-drawn `bg-raised` popup with the session theme (follows light/dark). Account rows are `34px` with a `24px` square `--app` index chip (`01`, `02`, … from the six-hue cycle, black mono number), the name in Archivo `15px` `ink` and the native submenu arrow revealed on hover; the product submenu has `34px` rows with an `8px` brand square (`#2ea5fa` League, `#dac604` TFT, `#ff4655` VALORANT) and uppercase Geist Mono Semibold `11px` labels. Empty state reads `NO SAVED ACCOUNTS` in mono `faint`. Account submenus stay enabled. Only the running product for its tracked account is dimmed and disabled. Hover inverts the row to `invert-bg`/`invert-fg`; no shadows, radii or extra hues.

### Blocked-close banner

- A blocked close attempt (window X or native close) reveals a compact full-width alert beneath the title strip: 20px horizontal / 10px vertical padding, 13px body text, sunken background and bottom hairline. For League it reads "League is running. Close League first." TFT/Valorant name their game; other busy operations ask the user to wait. It clears when the operation and backup finish.

### Update banner
- Only when a newer GitHub release exists: a full-width strip directly under the eyebrow bar (`bg-sunken`, bottom `1px line`, `40px` horizontal padding, `12px` vertical). An `8px` `accent-ink` square leads a flex text block with the HUD label `UPDATE AVAILABLE · vX.Y.Z` in `accent-ink` and one Inter `14px` `muted` sentence (`A newer qSwitch release is available. You are running vA.B.C.`).
- Right-aligned action cluster: primary **UPDATE AND RESTART** (`arrow-right` icon) and outline **LATER**. **OPEN RELEASE** replaces the primary action in dev builds or when the release lacks a verifiable executable. Both actions are disabled while a dialog, game launch, backup or operation is active. The status bar shows when a download is in progress and reports failures. The banner carries `Role::Banner` and an accessible label naming the version.

### Navigation / title strip
- qSwitch's `48px` strip: logo mark, `qSwitch` wordmark, hairline divider, `RIOT ACCOUNT PROFILES` HUD label, saved count (`NO ALTER EGOS` or `03 ALTER EGOS`), then full-height `48×48px` Minimize / Maximize-Restore / Close cells separated by `1px line` borders. The left area is the window drag region with native snap-layout hit testing; window buttons remain reachable by click, Enter and Space.

### Icons
- `16px` monochrome stroke icons drawn on GPUI canvas (`2px` stroke, round caps/joins) in `src/ui.rs`: plus, refresh, play, trash, check, arrow-right, close, minimize, maximize, restore. They inherit the parent text color, so hover/focus color changes apply automatically. No icon font or external icon dependency is bundled.

## Particle background

- Favourites uses 24 particles (the main canvas keeps 80). It has its own clipped particle entity behind the column contents, using the Theme orange token `favourites_particles` (`#f26b1d`). It shares the main field motion, opacity, frame limit, mouse response, reduced-motion and inactive-window rules.

- `src/particles.rs` mounts a subtle interactive canvas layer inside `main`, behind the transparent `frame` and its content. It draws ~80 drifting dots in `t.accent` at `0.15–0.35` opacity (`1.2–2.8px` radius), wrapping at the edges. It must never sit above content or block clicks/focus.
- Cursor proximity (`~120px`, strength `500`, damping `2.4`) gently pushes particles away; they relax back to their base drift. Optional connecting lines under `100px` are off by default and cap the particle count at 120.
- Updates are timer-driven at `30 FPS` max with real-time `dt`, pause when the window is minimized or inactive, and are skipped when `App::reduce_motion` is set or the `particles::ENABLED` master switch is false (in which case no particle entity or frames exist). Keep per-frame work allocation-free and only notify the particle entity, never `Switcher`.

## Motion

- Hover inversions, status changes and row rule changes apply immediately; there are no interpolated hover transitions in the current GPUI build.
- Dialogs fade in with `opacity 0→1` over `160ms` ease-in-out using GPUI's `with_animation`. GPUI automatically renders a single static frame when reduced motion is enabled (`App::reduce_motion`), so the dialog still appears without animating.
- The League role picker grows from zero height to `60px` over `200ms` with cubic Bézier ease-out, using control points `(1/3, 1)` and `(2/3, 1)`. It reveals the `48px` role choices and `12px` gap beneath them. Picking a role or clicking its selector again collapses and fades the row along the reverse curve. Escape or a click outside collapses the expanded row before dismissing the dialog. Switching selectors while the picker is open keeps the row expanded. Reduced motion applies each change immediately.
- **Reduced motion**: honor Windows "Show animations" off; disable transforms and nonessential animation, keep only state changes. The particle layer is not created when reduced motion is enabled; test any new animation against a reduced-motion frame.
- Avoid: spring physics, overshoot, parallax, pulsing glow, skeleton shimmer, gradient text. Hover feedback is color/opacity only; no lifts.

## Imagery and illustration

- Product screenshots are framed flush at `16:10`, `1px line` below, on `bg-sunken`, with `cover` cropping. Hover zoom is `1.03` over `500ms`.
- Profile avatars are square (`52px`) and bordered with a `1px line`; real League summoner icons are cached and cover-cropped, with a square `--app`-filled index placeholder when unavailable. No circular avatars.
- Decorative story is minimal: flat geometric logo mark in accent blue (`#4e7bfb`), registration ticks, hairline grid, optional snow/scanline effect only where it earns its place. No stock photos, no glassmorphism cards.

## Voice and copy

- Plain, confident, technical. Short declarative sentences, no exclamation marks, no marketing fluff. Small chrome captions carry dry humour: title count `03 ALTER EGOS` (`NO ALTER EGOS` when empty), profile caption `SAME PLAYER · v0.3.0`. Main explanatory copy, action labels and errors stay factual.
- Sentence case for headings and body; UPPERCASE only in HUD labels/buttons/chips.
- Labels are concrete and match what happens: "Add account", "Save current login", "Log into another account", "Prepare new account", "Delete profile", "Launch League", "Launch TFT", "Launch Valorant", "Appear as offline", and action-specific confirmation buttons like "DELETE PROFILE" / "OVERWRITE ACCOUNT". Captions are factual mono metadata (`SAME PLAYER · v0.3.0`, `LEAGUE LVL 472`); don't invent timestamps, levels or statuses for accounts without recorded data.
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
TftYellow   = 0xdac604    // Teamfight Tactics launch button fill
ValorantRed = 0xff4655    // VALORANT logo red, launch button fill
BrandInk    = 0x101014    // text/icon on game launch buttons
Radius      = 0
Border      = 1px Line / LineStrong
```

Fonts are declared in `register_fonts` / `font_display`, `font_body`, `font_editorial` and `font_mono` in `src/ui.rs`. Focus rings use `focus_ring(color)` (2px spread shadow) so focusing never changes layout.
