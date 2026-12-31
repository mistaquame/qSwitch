# qSwitch agent guide

Native Windows Rust + GPUI app: save Riot Client sessions and launch League, TFT or Valorant under a chosen profile. One executable; no Playnite, Electron/WebView, Godot or background service. Reuse existing modules; avoid unrequested dependencies, frameworks, settings or abstractions.

Read [DESIGN.md](DESIGN.md) before UI work; update it for visual changes. Update this guide when documented behaviour, layout or build commands change. Riot behaviour reference: `F:\Programmiershit\hermesstuff\RiotSwitcher\RiotSwitcher.cs`; port Riot logic only, not Playnite integration/packaging.

## Files and runtime

| File | Responsibility |
|---|---|
| `src/main.rs` | GPUI entry/window, single instance, release Windows subsystem |
| `src/riot.rs` | Windows/process/filesystem side effects, registry/client lookup, launch constants, loopback/HTTPS APIs, tracking, queue/join automation |
| `src/profiles.rs` | Store CRUD/swap/backup, validation, paths/persistence; explicit roots for safe tests |
| `src/chat.rs` | In-memory Riot authentication, TLS XMPP roster/presence and party metadata |
| `src/deceive.rs` | In-process config/chat proxy, affinity, offline rewrite, certificate cache |
| `src/ui.rs` | GPUI entities/actions/dialogs, fonts/icons, `Theme`/`APP_HUES`; single colour-token source |
| `src/particles.rs`, `src/devlog.rs` | Optional particle layer; debug logging without credentials |
| `assets/fonts/`, `LICENSES/` | Archivo, Inter, Instrument Serif Italic, Geist Mono; font OFL and GPUI Apache licences |
| `assets/icon.{png,svg,ico,rc}`, `build.rs` | q Mark PNG master, SVG wrapper and multi-size executable/window icon resources |
| `src/role-icons/` | Embedded League role PNGs, desaturated when decoded |
| `third_party/gpui_platform_windows/` | GPUI 0.3.0 demand-driven-frame patch; see `third_party/README.md` |
| `Cargo.toml`, `rust-toolchain.toml` | Dependencies/GPUI 0.3.x pin, backend patch, Rust 1.100.0, edition 2024, `x86_64-pc-windows-msvc` |

Use GPUI entities and `cx.notify()`. Process waits, copies and network/game polling run off the UI thread via the background executor/OS threads. Use explicit `Command` arguments and Win32/`winreg`, not shell strings or parsed `tasklist`/`reg query`. Check APIs against the pinned GPUI source/version before changing view code. Keep `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` in `main.rs`.

## Storage and safety

Resolve Windows known folders; paths below describe locations, not baked environment strings.

| Location | Contents |
|---|---|
| `%LOCALAPPDATA%\Riot Games\Riot Client\Data` | Active Riot session |
| `%APPDATA%\qSwitch\Profiles\<name>\` | Saved sessions, including live tokens |
| Beside `Profiles\`: `active-profile.txt`, `profile-order.txt` | UI-selected profile; badge-drag order/renumbering |
| `favourites.txt` | Global `friend<TAB>source-profile` lines; accept legacy source-less names |
| `appear-offline.txt`, `active-launch.txt` | `on`/`off`; tracked product key + profile name only |
| `theme.txt` | Saved `light` or `dark` choice. Use the OS theme when absent. |
| `Avatars\`, `Levels\`, `Notes\` | Image/numeric/rank/note metadata only, outside session folders; `Avatars/friends.txt` maps source + friend names to icon IDs, shared PNGs live in `Avatars/images/` |
| `Deceive\localhostCert.pfx` | Cached proxy certificate |

- Names become folders: trim; reject empty, `.`/`..`, controls, `<>:"/\|?*`, trailing dots/spaces and Windows device names (`CON/PRN/AUX/NUL`, `COM1`?`COM9`, `LPT1`?`LPT9`). Compare case-insensitively; reject rather than sanitize. Notes: optional, single line, max 80 characters.
- Never log/commit/upload profile contents, settings dumps, credentials, raw API bodies, auth/presence stanzas or proxy headers. Log profile names, session lifecycle and error text only. Ignore `Profiles/` and local fixtures in Git; keep session data, fixtures and Riot assets out of `assets/`.
- Roster access/refresh/entitlements/PAS tokens stay in RAM and never update saved profiles or metadata. Send credentials only for the required Riot authentication/forwarding paths below, never arbitrary endpoints.
- Serialize operations; disable conflicting actions while busy. Before session mutation close the configured Riot/game processes and **wait until gone**, retrying to a timeout. Retry file locks briefly, then report the real failure; never continue after a failed copy/swap.
- Delete active `Data` only for an immediate swap from a valid profile or confirmed **Prepare for new account**. Delete-profile must never remove active `Data`.
- Save/overwrite/backup through a temporary sibling directory, replacing only after a complete copy; preserve the previous good backup if replacement fails. Active selection must survive `.qswitch-txn-*` staging windows.
- Session replacements retain the previous tree in a transaction named for its destination. On startup and before session work, restore that tree if the destination is missing and the staged copy is still present. Restore active `Data` only with Riot processes closed. If both copies and the destination exist, report the conflict and preserve them. Leave older unnamed staging folders alone.

## Riot constants

Keep process names, registry key and launch args centralized in `src/riot.rs`.

Client lookup: `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Riot Game Riot_Client.` ? `InstallLocation` ? `RiotClientServices.exe`; fallback `C:\Riot Games\Riot Client\RiotClientServices.exe`. Error if neither exists; do not guess.

All products use `--launch-patchline=live --allow-direct-launch` (without direct-launch the 2026 client opens its home page).

| Product | `--launch-product=` | Tracked process |
|---|---|---|
| League | `league_of_legends` | `LeagueClient` |
| TFT | `teamfighttactics` | `TFTClient-Win64-Shipping` |
| Valorant | `valorant` | `VALORANT-Win64-Shipping` |

Close/wait list: `RiotClientServices`, `RiotClientUx`, `RiotClientUxRender`, `Riot Client`, `RiotClientElectron`, `RiotClientCrashHandler`, `LeagueClient`, `LeagueClientUx`, `LeagueClientUxRender`, `League of Legends`, `TFTClient`, `TFTClient-Win64-Shipping`, `VALORANT-Win64-Shipping`, `VALORANT`.

## Session lifecycle

- **Add profile:** read Riot ID via `/player-account/aliases/v1/display-name`, fallback session `userInfo`; derive `gameName#tagLine`, validate, ask only for a note, confirm case-insensitive overwrite. Then close/wait and copy active `Data` to the profile. Missing `Data` is an error. For Save current login and I?ve signed in, require a saved Riot Client refresh token before showing Save account. Keep the current dialog open on failure. Recheck the staged copy before committing a save or overwrite. Show a red reminder to tick **Stay signed in** and red warnings for missing or unreadable saved logins. The local check cannot determine token expiry. Require **Stay signed in**; never ask users to **Sign Out**, which revokes saved tokens.
- **Prepare for new account:** confirm clearing the local login; close/wait, delete active `Data` only, start Riot Client without args. Saved profiles/tokens remain intact and unrevoked; user logs in and returns to Add.
- **Launch:** require an existing profile and no conflicting operation/tracked launch. If offline mode is on, finish proxy/DNS/certificate setup **before** closing Riot or touching `Data`; failure leaves the active session untouched. Close/wait, swap profile ? active `Data`; abort on failure. Write the launch marker before spawning with product args (+ config URL when offline). Wait up to 3 minutes for the tracked process, then track until exit. On timeout, close Riot and wait for its processes to exit before clearing the marker. If cleanup fails, report it and keep watching until Riot closes or the game starts and can be tracked. Never record metadata for a game that did not start.
- **CHANGE ACCOUNT:** while a product runs, its launch buttons become CHANGE ACCOUNT; other conflicting actions remain disabled. Choose League start options first (TFT/Valorant switch directly), stop the old game/client, back up its profile, and launch the new profile only after successful cleanup.
- **Exit/backup:** after the tracked process exits, wait ~2s for session flush; back up active `Data` into **that launched profile only**, then close remaining Riot processes. If backup failed and cleanup succeeded, retry once. Report remaining failures and retain the marker until backup succeeds. An unfinished marker protects existing active `Data` from another launch. To resolve it, save the matching Riot login or confirm **Prepare for new account** to clear the local session. After successful backup, persist the captured League icon and, for League launches, level and Solo/Duo rank (`/lol-ranked/v1/current-ranked-stats`). Show e.g. `LEAGUE LVL 472 ? EMERALD 1`; do not invent missing metadata. Delete clears metadata/notes; overwrite clears old level/rank.
- **Resume:** require a running product and a complete signed-in Riot ID (`gameName#tagLine`) that matches a saved profile. With a marker, the verified profile must also match the marker. Retain the marker if the game has stopped or the saved profile is unavailable. Clear and warn on an invalid marker or unverifiable identity for a running game. Recheck the account and game before beginning tracking, then record the verified launch for backup. A running unmarked game may resume when its Riot ID matches a saved profile. Resumed games cannot attach the offline proxy.
- Blocked close attempts show a small alert beneath the title strip naming the tracked game ("League is running. Close League first."); other work asks the user to wait. Clear after operation/backup completion.
- Block/warn on quit during work/tracking, or keep the app alive through backup; forced exit cannot guarantee backup.
- **Delete:** confirm, remove only that saved profile and metadata; clear its active UI selection.

### League start options and joining

- Dialog: **CLIENT ONLY** or Solo/Duo 420, Flex 440, ARAM Mayhem 2400, Arena 1750. Known level <30 replaces ranked choices with Normal 430/Swiftplay 480. CLIENT ONLY sets `queue: None`, `join: None`, `start_queue: false`, regardless of checkbox; tracking/offline/backup still apply.
- League start controls are mouse-only: no keyboard activation, tab stops or focus rings; keep Escape dismissal.
- League dialog footer uses two rows: 48px roles and queue buttons together above, then 48px START THE QUEUE and CLIENT ONLY together below. The role picker expands and fades in over 200ms with cubic Bézier ease-out. Picking a role, toggling its selector, or dismissing the dialog collapses and fades the row along the reverse curve. Reduced motion applies these changes immediately.
- Two 48px icon-only role selectors default TOP/JUNGLE, offer TOP/JUNGLE/MID/BOT/SUPPORT/FILL, and swap duplicate selections. **START THE QUEUE** defaults off: create lobby only unless checked. Wait for `/lol-lobby/v2/eligibility/initial-configuration-complete` = `true`; POST `/lol-lobby/v2/lobby`, set Solo/Duo/Flex/Normal roles at `/lol-lobby/v2/lobby/members/localMember/position-preferences`, optionally POST `/lol-lobby/v2/lobby/matchmaking/search`. Retry transient HTTP 423. Never auto-accept ready checks. Queue failures still track/back up and report on exit.
- Favourite join appears as play + lobby type (Duo/Flex/ARAM/Arena; Normal/Swift/Lobby fallbacks), immediately before ? on the same row. Keep `LeagueParty` ID/label in memory so queue changes update live. Reject ambiguous duplicate friend names/missing source profiles; launch the saved source account, or current roster account for legacy source-less favourites.
- Join reuses `Operation::Launch` with `Some(LeagueJoin)` and no queue setup. Once summoner/lobby config is ready, recheck `/lol-chat/v1/friends` by PUUID for the **same open party**, POST `/lol-lobby/v2/party/{partyId}/join` on loopback, retry temporary locks, and verify `/lol-lobby/v2/lobby` reports that party. Timeout after 2 minutes/rejection reports immediately but keeps League tracked/backed up. No automatic invites, matchmaking or ready-check acceptance.

## Friends and offline proxy

**Roster (`src/chat.rs`):** extract only `psl ? authorization ? riot-client ? refresh_token` from the active profile's `RiotGamesPrivateSettings.yaml`. Mint access at `auth.riotgames.com/token`, entitlements at `entitlements.auth.riotgames.com/api/token/v1`, PAS at `riot-geo.pas.si.riotgames.com/pas/v1/service/chat`, and fetch `clientconfig.rpg.riotgames.com`. Connect TLS only to Riot-configured `chat.affinities[affinity]` or `chat.host`, `chat.port` (default 5223); map region domains (`euw1 ? eu1.pvp.net`, `na1 ? na2.pvp.net`). Authenticate `X-Riot-RSO-PAS`, bind/session, request `jabber:iq:riotgames:roster`, send presence, heartbeat with one space every 150s. Tokens remain in RAM; expiry reconnects.

Connect eagerly on startup/active-profile selection/offline toggle; UI polls shared roster every 500ms. Refuse connection during any Riot/game process or operation, drop before operations, restart after cleanup when no game remains. Failed chat shows **Friends unavailable**, retries on selection/toggle/picker open, and never blocks launch/swap/backup. Online = non-`unavailable` presence with non-empty `<games>` (includes Riot Mobile/keystone). Offline mode sends `<presence><show>offline</show><status/></presence>` instead of `<presence/>`.

League party payload `<games><league_of_legends><p>` accepts plain/base64 JSON, optionally JSON-string wrapped. Parse nested `pty`; `hosting_*` states are lobbies. Reject closed/full parties, queued/in-game friends, TFT and invalid/beyond-bound IDs; `isPartyOpen: false` overrides stale `ptyType: open`. Never persist/log raw presence or party/PUUID data.

**Proxy (`src/deceive.rs`):** Rust implementation only; never fetch/run `Deceive.exe`. Use random loopback config and TLS-chat ports; append `--client-config-url=http://127.0.0.1:<configPort>`. Rewrite `chat.host/port/affinities` to localhost, choose real upstream via GeoPas/config, rewrite outgoing presence to hide online/game activity. Forward Riot's `Authorization`, `X-Riot-Entitlements-JWT`, User-Agent only to fixed config/GeoPas hosts, chat only to the Riot-configured upstream. Stop proxy when operation/game ends.

Require `deceive-localhost.molenzwiebel.xyz` ? `127.0.0.1`; cache the public certificate from `https://mln.cx/deceive/localhost.pfx` over verified HTTPS. If DNS is missing, UAC-elevate self with `--install-hosts-entry`: append `127.0.0.1 deceive-localhost.molenzwiebel.xyz` only if absent, reject conflicting mappings unchanged, run `ipconfig /flushdns`. Helper must skip GPUI/single-instance mutex; cancellation/setup failure aborts launch before session mutation.

## UI constraints

- Show the q Mark in the Windows notification area for the lifetime of the app window. Left-click restores or foregrounds the window. Restore the icon if Explorer recreates the taskbar. The tray menu dims only the running product for its tracked account. Selecting another tray launch stops the current game and backs up its session before launching the chosen product.

- Startup window is centered at 1280 x 760px; minimum remains 720 x 640px with responsive action wrapping.

- The title strip shows qSwitch and its version. The Profiles toolbar holds Add Account when profiles exist. The empty state holds that action when no profiles are saved. Dialogs lead with their task title. The favourites picker also shows its active account.

- Profile buttons: League/TFT/Valorant, square note before League, delete. Row click selects the UI-active account. Reserve the `APP_HUES` row tint and top rule for that account, including on hover. Badge drag reorders/renumbers persistently. Hues use a positional six-colour cycle and change on reorder.
- Favourites show 32px square summoner icons from roster/League presence; public images load off-thread and are cached persistently with source-account/name mappings under `Avatars`. Restore cached mappings and bounded PNGs off-thread during startup before enabling launches. Cache writes merge atomically across download workers. Missing/ambiguous icons use an initial placeholder; no extra account connections or saved-session writes.
- For a tracked League launch/resume, capture `/lol-chat/v1/friends` icon IDs only when favourites from that source account lack loaded icons, including offline friends. Retry at most every 5 seconds until IDs resolve; no friend-icon requests when none are missing. Apply after tracking via the existing background image loader; no status updates or extra chat connections.
- Favourite rows show subtle green (online) / red (offline) backgrounds instead of dots; unavailable stays neutral grey. Only ready, unambiguous presence from the selected source account is current; legacy source-less favourites use the selection. Non-active accounts remain neutral. Picker dots stay unchanged. When a tracked launch of the same active account interrupts chat, keep the last ready favourite statuses until the new roster is ready or fails; switching account does not carry them over.
- Favourites: fixed 260px right column, own header/add/list/scroll, live dots and remove; source account below name. Picker shows active account in header, filters by display name, sorts online first, hides favourites, stays open after adding.
- Confirm delete/overwrite/prepare with action-specific labels. Support Escape/Cancel/scrim dismissal (including cancelling League CHANGE ACCOUNT); show validation inline. Disable conflicting launch/destructive controls and offline switch during dialogs/operations. Focus rings must not shift layout. Keep one progress/error status line.
- Embed/register fonts via `include_bytes!`/`cx.text_system().add_fonts` in `ui::open`; fall back to Segoe UI/Georgia/Consolas on failure.
- At startup, check `api.github.com/repos/mistaquame/qSwitch/releases/latest` off-thread, with no profile/session data. For a newer stable `vX.Y.Z`, **UPDATE AND RESTART** is available in packaged builds when the GitHub release has an uploaded `qswitch.exe` with a SHA-256 digest. **OPEN RELEASE** is the fallback for dev builds or releases without a verifiable asset. **LATER** dismisses the banner.
- Updates require idle qSwitch and no running game. Download from the fixed repository over HTTPS, follow only HTTPS redirects and verify the submitted size and SHA-256 before replacing the executable. Stage beside the running executable, restore the previous image if replacement or restart fails, and delete it after the new window opens. Keep session directories out of the update path. Repository stays public and tags match Cargo version.
- Favourites uses 24 orange particles (main canvas: 80) in a separate particle entity behind its contents, clipped to the column, with the same motion and lifecycle rules.
- Particles: `Entity<ParticleField>` behind transparent frame; only its own entity notifies at ~30 FPS. Pause inactive/minimized, skip reduced motion; `particles::ENABLED = false` means no entity/frames. No particle mouse handlers that interfere with input.

## Releases

- When publishing a new tagged GitHub release, include a very condensed changelog in the release description: a short bullet-point list of the main user-visible changes since the previous release, one brief line per change. Summarize actual changes; omit commit dumps and implementation details. Keep the release tag aligned with the Cargo version. Store the notes in `.github/release-notes/<tag>.md`; the tag workflow requires this file and publishes it with `qswitch.exe`.

## Build and verification

From project root: `cargo fmt`, `cargo check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo run`.

For changes to the vendored GPUI backend, also run `cargo test -p gpui_platform_windows --lib -- --skip platform::tests::test_clipboard`; root app tests do not run dependency tests.

After code changes, rebuild/restart the running `cargo run` dev instance and report restart. Close an idle instance only; if tracking/busy, wait for completion and backup instead of killing it. Documentation-only changes need no app restart.

Tests use explicit temporary roots; **never touch real Riot installs, AppData or running processes**. Cover:

- Name validation/case collisions; save/overwrite refusal/missing Data/swap/backup/delete and staging safety.
- Product args/offline config URL, queue IDs/payloads/roles/gameflow, CLIENT ONLY ignoring matchmaking.
- Offline persistence, hosts append/conflicts, config host/port/affinity/fallback/JWT, presence rewrite/split stanzas.
- Active-profile persistence/deletion/staging survival, favourites validation/load/save/legacy sources.
- Refresh-token extraction/form encoding, chat endpoints/region domains, XMPP splitting/roster/presence/self exclusion/unavailable/offline gating.
- Plain/encoded/wrapped party parsing, closed/full/invalid parties, source-account choice/duplicate names, queue labels/live changes, same-friend/same-party revalidation.

**Manual checks only when asked (mutate real sessions):** save A (Stay signed in), prepare without losing A, sign in/save B; launch both into correct League lobbies with roles and optional matchmaking (accept ready checks manually), test CLIENT ONLY/CHANGE ACCOUNT; exit and verify backup/cleanup/resume; repeat Valorant/TFT and verify standalone TFT product/process/direct-launch; delete without touching active Data; test picker/header/search/add/live dots, offline visibility from another client, roster stop/restart through games, and favourite joining/source account/stale or full party failures.

**Known limits:** Riot chat/private LCU can change; handshake verified 2026-12-25, encoded Flex-party detection 2026-12-26. Actual friend-lobby joining still needs live verification; a party can close/fill during startup. Standalone TFT launching needs live verification; Valorant has no reference play action, so verify client behaviour when changing it. Keep failures visible without sacrificing tracking/backup.

## Ponytail

Apply `~/.agents/skills/ponytail/SKILL.md` on coding tasks: smallest complete change, reuse existing code, no speculative layers. Default `full`; `/ponytail lite|full|ultra` persists until ?stop ponytail?/?normal mode?. Read once; retain required validation, data-loss prevention, token security and user scope. Add a small check for new nontrivial logic. End replies with 1?2 lines on unchecked/skipped work and material risk.

## Context Mode

Use Context Mode (`context-mode` MCP and relevant `ctx-*` skills in `~/.agents/skills/`) only when it is likely to save more conversation tokens than its instructions, tool calls and results consume. The goal is net token savings, not MCP usage. This repo's selective-use instruction takes precedence over skill guidance that routes every command through Context Mode.

- Use direct tools for small reads, edits, `git status`, known file locations and narrow `rg` searches. Do not wrap already-small output in another tool call.
- Use `ctx_execute`, `ctx_execute_file` or `ctx_batch_execute` to process potentially large build/test output, logs, diffs, JSON or long files. Filter inside the execution and print only the needed findings: exit status, failure details, relevant line numbers and a short test summary. Do not dump whole files or rely on automatic truncation to reduce them afterward.
- Batch independent questions about the same data. Reuse results already in the conversation; do not read or index them again. Index a file/document only when repeated queries are likely to cost less than repeated reads. Search with specific terms, a source filter and a small result limit.
- Discover only the tool needed and read only the applicable skill, once per conversation. Reuse loaded instructions; do not enumerate tool catalogs or load every `ctx-*` skill.
- Do not routinely call `ctx_stats`, `ctx_doctor`, `ctx_insight`, `ctx_upgrade` or `ctx_purge`, or report savings after tasks. Use stats when the user asks; diagnose a concrete tool failure only if doing so helps finish the task. Treat reported token/cost savings as estimates, not verified billing savings.
- Never index session-token files, raw Riot API responses, credentials or presence stanzas. Token savings must not reduce required validation, tests or error handling.

## Codebase Memory MCP

Use Codebase Memory (`codebase-memory-mcp`) only when a focused structural query is likely to save tokens over direct source inspection: locating an unknown helper, finding callers or tracing impact across files. Prefer a narrow `rg` search or short source read for known files, literal strings, UI labels and small edits. There is no mandatory graph preflight for each task.

- The project root is `F:\Programmiershit\hermesstuff\qSwitch`. It already has a Git repository and an existing graph index; do not assume it needs initial indexing. Do not re-index after every edit. Refresh only when relevant results are missing/stale and further graph queries justify the cost; otherwise inspect the source directly.
- Scope `search_graph`/`trace_path` queries to the relevant symbol or file, request only needed fields and start with a small limit (about 3–5 results) and output budget (about 1,000 tokens where supported). Expand only to resolve a specific unanswered question. Avoid whole-project architecture dumps for local changes.
- Call `index_status` or `check_index_coverage` only when readiness/freshness matters to a graph claim you intend to rely on. Request minimal diagnostics and exact paths. Summarize oversized MCP responses inside the tool orchestration before returning them to the conversation: retain status, freshness and relevant warnings, not full coverage records, edge lists or tool metadata.
- Treat graph results as navigation hints. Read the relevant source before editing or making correctness claims; graph results cannot establish live Riot behaviour or replace tests. When source verification is sufficient, skip extra graph verification calls.
- If a query is unhelpful, incomplete or unavailable, use direct search instead of repeatedly diagnosing the MCP. Do not claim measured token savings for Codebase Memory without measurements.
