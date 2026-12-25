# qSwitch agent guide

qSwitch is a native Windows desktop app in Rust + GPUI. It launches League of Legends or Valorant under a chosen Riot account by swapping the Riot Client's local session data between saved profiles.

Read [DESIGN.md](DESIGN.md) before changing UI. It holds the visual language derived from getartcraft.com (tokens, type, components, motion). Keep DESIGN.md updated whenever UI or visual design changes, and keep this AGENTS.md updated whenever the code layout, build/test commands, or behavior described here changes.

The behavioral reference is the Playnite C# plugin at `F:\Programmiershit\hermesstuff\RiotSwitcher\` (mainly `RiotSwitcher.cs`). Port its Riot Client logic; leave behind everything Playnite-specific (SDK events, game database entries, sidebar items, plugin settings, `.pext` packaging).

## Goal and scope

- A normal GPUI window that lists saved profiles, each with a **League** and a **Valorant** launch button.
- **Add profile** captures the currently logged-in Riot session as a profile named by the signed-in Riot ID (`gameName#tagLine`), with an optional profile note shown next to the name. Each row has a square note button before League launch to edit or clear that profile's note.
- **Prepare for new account** safely resets the active local Riot login so the user can log into another account.
- **Delete profile** removes a saved profile after confirmation.
- Drag a profile's number badge onto another row to reorder profiles; the order is saved in `profile-order.txt` beside `Profiles\` and numbers renumber to match.
- One native executable. No Playnite, no Godot, no Electron/WebView, no background service. Windows only.

## Riot integration contract

| Item | Value / behaviour |
|---|---|
| Active session data | `%LOCALAPPDATA%\Riot Games\Riot Client\Data` |
| Profile storage | `%APPDATA%\qSwitch\Profiles\<ProfileName>\` (resolve via known folders, not baked env strings) |
| Riot Client path | Read `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Riot Game Riot_Client.` → `InstallLocation` → `RiotClientServices.exe`. Fallback: `C:\Riot Games\Riot Client\RiotClientServices.exe`. If neither exists, show an error; don't guess. |
| League launch args | `--launch-product=league_of_legends --launch-patchline=live --allow-direct-launch` |
| Valorant launch args | `--launch-product=valorant --launch-patchline=live --allow-direct-launch` (reference has no Valorant play action; verify against the live client if launch behaviour changes) |
| League game process | `LeagueClient` |
| Valorant game process | `VALORANT-Win64-Shipping` |
| Processes to kill before touching `Data` | `RiotClientServices`, `RiotClientUx`, `RiotClientUxRender`, `Riot Client`, `RiotClientElectron`, `RiotClientCrashHandler`, `LeagueClient`, `LeagueClientUx`, `LeagueClientUxRender`, `League of Legends`, `VALORANT-Win64-Shipping`, `VALORANT` |

`--allow-direct-launch` matters: without it Riot's 2026 client just opens the Riot Client home page. Keep Riot's process names, registry key and launch arguments in one place in `src/riot.rs`.

### Lifecycle

All operations below start by closing the Riot processes in the table and **waiting until they are actually gone** (retry with a timeout; the reference sleeps 1s). If a file is still locked, retry briefly and then fail with the real error — never continue as if the copy succeeded.

1. **Save current session (Add profile)**
   - Read the signed-in Riot ID from Riot Client's local API (`/player-account/aliases/v1/display-name`, falling back to the session `userInfo`) and use it as the profile name; ask only for an optional note (max 80 characters, single line). Validate the derived name as below; if a profile with that name exists (case-insensitive), ask before overwriting.
   - Kill Riot processes and wait.
   - Recursively copy the active `Data` folder to `Profiles\<name>`. Missing `Data` is an error: the user must run Riot Client once and log in first.
   - Never make the user click "Sign Out" first; that revokes the token server-side. The "Prepare for new account" flow exists for that reason, and the Riot Client must have **Stay signed in** checked when the account was logged in.

2. **Prepare for new account**
   - Confirm with the user (clears the active local session).
   - Kill Riot processes and wait.
   - Delete the active `Data` folder. **Do not touch `Profiles\`.**
   - Start `RiotClientServices.exe` with no arguments so the user can log into the next account. There is nothing left to launch afterward; the user comes back and adds a profile.
   - The old tokens still exist in saved profiles; nothing is revoked on Riot's servers.

3. **Launch (League or Valorant under a profile)**
   - Refuse to launch while another operation or a tracked game launch is in progress.
   - Profile folder must exist; otherwise show an error and do not launch.
   - Kill Riot processes and wait.
   - Replace active `Data` with the profile folder's contents (delete active `Data`, copy profile → active). If the swap fails, stop and report — never launch with the wrong session.
   - Spawn `RiotClientServices.exe` with the product's launch arguments.
   - For League launches, first ask which queue to enter: Solo/Duo (420), Flex (440), ARAM (450), or Arena (1700). On the left of the queue buttons are two 48px square icon-only role selectors (primary and secondary, default TOP/JUNGLE) using League's role icons; clicking one reveals all six role icons (TOP, JUNGLE, MID, BOT, SUPPORT, FILL), and choosing the other box's role swaps them. The dialog has a **START THE QUEUE** checkbox, unchecked by default: unchecked creates the lobby only, checked also starts matchmaking. Wait for `/lol-lobby/v2/eligibility/initial-configuration-complete` to return `true` before creating the lobby, then create through the League Client local API (`/lol-lobby/v2/lobby`), set role preferences for Solo/Duo and Flex (`/lol-lobby/v2/lobby/members/localMember/position-preferences`), and, only when checked, start matchmaking (`/lol-lobby/v2/lobby/matchmaking/search`), retrying transient HTTP 423 lock responses. Never auto-accept ready checks; the user accepts manually. Queue setup failures must not skip tracking or backup; report them when the game exits.
   - Wait for the game process (`LeagueClient` or `VALORANT-Win64-Shipping`) to appear, then track it until exit. Time out with a clear error if the game never starts.
   - While the launched product's game is open, that product's profile buttons become **CHANGE ACCOUNT** instead of being greyed out: pressing one closes the running game and Riot Client, backs up the current profile, and launches the selected profile's game once cleanup finishes. League **CHANGE ACCOUNT** asks for the queue first. Other actions stay disabled until the game exits.
   - While the game runs, capture the League icon and `summoner_level` from Riot Client's loopback session API; for League launches only, also poll the League Client's local API (`/lol-ranked/v1/current-ranked-stats`) for the Solo/Duo tier and division. Do not record metadata for games that never started.
   - Track a launched game with `%APPDATA%\qSwitch\active-launch.txt` (profile name and product only, no credentials) from before spawning until the backup attempt. If qSwitch is closed while the tracked game is still running and is reopened, it detects the marker and running game process, resumes tracking as that profile, keeps CHANGE ACCOUNT available, and still backs up on exit. If the marker's game is gone or its profile is missing, clear the marker and warn instead of guessing which session to back up. If another game is running without a marker, try matching the signed-in Riot ID against saved profile names and resume that profile; otherwise warn that it was launched outside qSwitch.

4. **Backup on game exit**
   - After the tracked game process exits, wait ~2s for Riot to flush its session files, then copy active `Data` → `Profiles\<name>` (overwriting the old backup).
   - Then kill the remaining Riot processes (reference does this as cleanup).
   - Only back up into the profile that was launched. A failed backup must be shown to the user, not swallowed.
   - After a successful backup, save the latest captured League icon and (for League launches) the latest captured League level and Solo/Duo rank under `qSwitch\Avatars` and `qSwitch\Levels`. Deleting a profile clears all of them; overwriting a profile clears the old level and rank because the new session has not started League. The UI shows the rank after the level, e.g. `LEAGUE LVL 472 · EMERALD 1`, when available.
   - If qSwitch is closed while a game is still running, backup cannot happen; warn on quit or keep the app alive until backup completes.

5. **Delete profile**
   - Confirm, then delete `Profiles\<name>`. Never delete the active `Data` folder here.

### Safety and data rules

- **Profile names become folder names.** Trim whitespace; reject empty names, `.`/`..`, control characters, any of `<>:"/\|?*`, trailing dots/spaces, and Windows reserved names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`). Compare names case-insensitively. Reject rather than silently sanitize, so the user can see what will be stored.
- **Profiles contain live Riot session tokens.** Never log file contents, token values or settings-file dumps (log profile names and errors only), never send them over the network, never commit them. `.gitignore` `Profiles/` and any local test fixtures. Cached avatars, `Levels/` metadata and `Notes/` profile notes live outside `Profiles/` and must contain only image/numeric/rank/note metadata, `active-launch.txt` may hold only the product key and profile name, never credentials or raw API responses.
- Don't delete the active `Data` folder unless it is immediately replaced from a valid saved profile, or the user confirmed "Prepare for new account".
- Avoid destroying a good profile backup with a half-finished copy: copy into a temp directory next to the target and swap/replace only on success. If replacing fails, leave the previous backup intact.
- Long-running work (process waits, recursive copies, polling for game exit) runs off the GPUI UI thread; disable the action buttons while busy so two operations can't interleave.

## Planned layout

| File | Responsibility |
|---|---|
| `src/main.rs` | Windows subsystem attribute, GPUI `Application` entry, window creation, single-instance guard if needed |
| `src/riot.rs` | All Windows side effects: registry lookup of `RiotClientServices.exe`, process kill/wait, recursive folder copy/delete, spawn Riot Client, launch-arg constants |
| `src/profiles.rs` | Profile store (`list`, `save`, `overwrite`, `delete`, `swap_in`, `backup`), name validation, paths; takes explicit paths/roots so it is testable without touching real Riot data |
| `src/ui.rs` | GPUI state/view: `Theme`, bundled font registration, stroke icons, title strip, profile list, dialogs, add/prepare/delete actions, busy + status/error display |
| `src/particles.rs` | Optional interactive canvas particle background, its config/master switch (`ENABLED`), 30 FPS timer loop and mouse repulsion |
| `assets/fonts/` | Bundled static fonts (Archivo, Inter, Instrument Serif Italic, Geist Mono); SIL OFL 1.1, see `LICENSES/FONTS-OFL-1.1.txt` |
| `assets/icon.svg`, `assets/icon.ico`, `assets/icon.rc`, `build.rs` | App icon source and Windows executable resource, used by Explorer and the GPUI window |
| `src/role-icons/` | League role position PNGs (gold + blue variants) embedded with `include_bytes!` for the queue role picker |
| `LICENSES/` | Third-party license texts (GPUI Apache-2.0, bundled fonts OFL 1.1) |
| `Cargo.toml` | `gpui` (pin the 0.3.x minor), `winreg` for the registry lookup, `windows-sys` (or `windows`) for process control |

Keep the module split small; don't add a state framework, plugin layer or config file nobody asked for. The app has no settings beyond the profile list.

### GPUI notes

- Target `x86_64-pc-windows-msvc` (installed toolchain: `stable`, 1.98.1). Use Rust edition 2024. Set `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` in `main.rs` so release builds don't flash a console.
- GPUI APIs move between minor versions. Check the docs/source for the version pinned in `Cargo.toml` (`docs.rs/gpui/<version>`) before writing view code; don't copy snippets from older GPUI apps or Zed source blindly.
- Hold app state in GPUI entities (`Entity<...>`, `cx.notify()`), and run Riot operations through GPUI's background executor (plus a plain OS thread where blocking Win32 waits are simpler), then post results back to the UI. Never block the render/event loop on `sleep`, process waits or folder copies.
- Use explicit arguments with `Command`; never build shell command strings. Prefer Win32 APIs / `winreg` over parsing `tasklist`/`reg query` output.
- Keep UI simple: profile list with League/Valorant launch, buttons for Add current profile / Prepare for new account / Delete, one status line for progress and errors. Disable destructive or launch buttons while an operation is running. Dialogs confirm destructive actions with action-specific button labels, support Escape/Cancel/scrim-click dismissal, and show account-name validation errors inline; focus ring styling must not shift layout. Keep `Theme`/`APP_HUES` in `src/ui.rs` as the single source for semantic colors instead of adding inline hexes.
- Fonts are embedded with `include_bytes!` from `assets/fonts/` and registered through `cx.text_system().add_fonts` in `ui::open`; if registration fails, the font helpers fall back to Segoe UI / Georgia / Consolas. Don't put session data, profile fixtures or Riot assets under `assets/`.
- At startup qSwitch queries the public GitHub Releases API (`api.github.com/repos/mistaquame/qSwitch/releases/latest`) off the UI thread and, when a newer `vX.Y.Z` release exists, shows a dismissible update banner. **OPEN RELEASE** opens the validated GitHub release URL via `ShellExecuteW`; **LATER** dismisses it. The repo must stay public for unauthenticated checks to work, and release tags must match the version in `Cargo.toml`. Never send profile or session data in the check.
- The particle background in `src/particles.rs` is an `Entity<ParticleField>` mounted behind the transparent `frame` inside `main`. It only notifies its own entity at ~30 FPS, pauses when inactive/minimized, is skipped under reduced motion, and is disabled by `particles::ENABLED = false` (no entity, no frames). Keep mouse handlers off the particle layer so clicks, focus and typing are unaffected.

## Build and check

Run from the project root:

```powershell
cargo fmt
cargo check
cargo clippy --all-targets -- -D warnings
cargo test
cargo run
```

After any code change, rebuild and restart the running dev instance (`qswitch.exe` started by `cargo run`) so the user is testing the latest build, then say that it was restarted. If qSwitch is busy tracking a game or another operation, wait for it to finish and back up instead of killing it mid-operation; an idle dev instance can be closed and started again with `cargo run`.

Tests must not touch the real Riot install, `%LOCALAPPDATA%`, `%APPDATA%` or running processes. Cover:

- Profile-name validation (valid names, case-insensitive collision, separators, `..`, reserved names, trailing dot/space).
- Save/overwrite/swap/backup/delete against temporary directories passed in explicitly, including missing `Data` and existing-profile overwrite refusal paths.
- Launch argument construction for both products, League queue IDs/lobby payloads and gameflow phase parsing.

## Manual verification (only when asked; mutates real Riot data)

1. Build and run `cargo run`.
2. With Riot Client logged into account A ("Stay signed in" checked), click **Add profile** → `A`; confirm `%APPDATA%\qSwitch\Profiles\A` is populated.
3. Click **Prepare for new account**; confirm Riot Client opens on a fresh login and profile `A` is still intact.
4. Log into account B ("Stay signed in"), add profile `B`.
5. Launch League from `A`, then from `B`, picking a queue in the prompt; confirm each game starts signed into the right account, enters the chosen lobby and starts matchmaking, and the Riot Client process was not just focused instead. Accept the ready check manually.
6. Close the game; confirm `Profiles\<name>` was refreshed (newer timestamps) and Riot processes were cleaned up.
7. Repeat with Valorant for at least one profile.
8. Delete a profile and confirm only its folder is removed.

## Ponytail

Use the `ponytail` skill (`~/.agents/skills/ponytail/SKILL.md`) on coding tasks in this repo: the smallest complete change that fully solves the task, reusing existing modules and patterns in `src/` before adding new code, dependencies or abstractions. Levels are `lite`, `full` (default) and `ultra` (`/ponytail lite|full|ultra`); it stays active for the session until the user says "stop ponytail" or "normal mode". End replies with one or two lines on what was skipped or not checked, and any risk the user must know. Never cut validation at trust boundaries, error handling that prevents data loss, security of session-token files, or anything the user asked for, and leave a small check for new non-trivial logic.

## Context Mode

Use Context Mode (MCP server `context-mode` in Orca; tools `ctx_execute`, `ctx_execute_file`, `ctx_batch_execute`, `ctx_index`, `ctx_search`, `ctx_fetch_and_index`, `ctx_stats`, `ctx_doctor`, `ctx_upgrade`, `ctx_purge`, `ctx_insight`; skills `ctx-*` in `~/.agents/skills/`) to keep large output out of the conversation. When a step counts, sums, filters or finds something in over about 20 lines (cargo build/clippy/test output, logs, large JSON, long files), run it with `ctx_execute` or `ctx_batch_execute` and print only the answer; a large result is indexed and cut to its best-matching parts, with `ctx_search` for the rest. Index durable project knowledge with `ctx_index` and query it with `ctx_search` instead of re-reading whole files. Use `ctx_stats` to report savings and `ctx_doctor` when the install looks broken. Normal tools are still fine for small output and edits — do not force `ctx_execute` on tiny results.

## Codebase Memory MCP

Use Codebase Memory MCP (`codebase-memory-mcp`) for structural questions once source exists, especially shared helpers, callers and change impact. No project is indexed yet; after the first `src/` code lands, call `index_repository` on the project root (`F:\Programmiershit\hermesstuff\qSwitch`) and re-index after structural changes (qSwitch is not a git repo, so there is no automatic watch). Run `index_status` for readiness and flagged files, and `check_index_coverage` on the exact paths you plan to cite before trusting graph results. Use `search_graph` to find symbols, `trace_path` for callers, callees and data flow, `get_architecture` for structure, `get_code_snippet` for exact source and `query_graph` for Cypher; use `detect_changes` to map an uncommitted diff to affected symbols and callers. Confirm Riot Client/registry behaviour, GPUI APIs and temp-directory tests against source and real runs; the graph cannot see those. Fall back to direct file search if the graph is incomplete or unavailable.
