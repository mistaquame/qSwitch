# qSwitch

A native Windows app for saving Riot Client sessions and launching League,
Teamfight Tactics (TFT), or Valorant under a saved account. Built with Rust
2024 and GPUI 0.3.x.

Run `cargo run` from this folder. Build a distributable executable with
`cargo build --release`; the result is `target/release/qswitch.exe`.
The project pins Rust 1.100.0 because the latest published GPUI uses APIs
that are unstable on 1.98.1. Rustup installs the project toolchain without
changing your global default. Cargo.lock records the resolved dependencies.

Choose **Add account**, then pick one of these paths:

- **Save current login**: name the account currently logged into Riot Client,
  then choose **Save account**.
- **Log into another account**: confirm clearing the active local login.
  qSwitch opens Riot Client and keeps the setup flow open. Sign in with
  **Stay signed in** checked, return to qSwitch, choose **I've signed in**,
  then name and save the account.

Save your current login before resetting it if you want to keep that account.
Saved accounts are preserved during the reset. Failed operations keep the
current setup step open for retry, and replacing an existing account requires
confirmation. Do not use Riot's **Sign Out** action: it revokes the saved token.

If saving reports access denied, the error identifies the blocked Riot process
or session path. qSwitch waits up to ten seconds for Riot processes to finish
closing and never continues session work while one is still running. Close a
blocked process manually and retry. If Riot was started as administrator,
qSwitch needs matching permissions to close it.

Profile pictures use League summoner icons. qSwitch reads the icon ID from the
signed-in Riot Client before closing it to save a profile, and during a tracked
game launch while the game is still running, then caches the public PNG from
Riot's Data Dragon CDN. League does not need to be running to save a profile.
Existing profiles get an icon when saved again, or after a tracked game exits. If
the lookup or download is unavailable, the session operation still completes and
qSwitch uses a cached icon or numbered placeholder. An overwritten profile does not keep the
previous account's icon when the new account's icon cannot be obtained.

Favourite summoner icons are also cached across restarts. Source-account/name
mappings live in `qSwitch/Avatars/friends.txt`, with shared PNGs in
`qSwitch/Avatars/images`. Startup restores cached icons before enabling launches;
accounts with complete icons need no friend-icon API requests. A tracked League
launch fills missing icons from its friend list, including offline friends.

Avatar metadata and images live under `qSwitch/Avatars` next to `Profiles` in
Roaming AppData, and are never copied into Riot's `Data` directory. Only a numeric
icon ID is sent to the public image CDN. The temporary local API password is
used only on loopback; redirects and proxy forwarding are disabled, and neither
that password nor the local metadata response is logged or saved.

qSwitch also shows a profile's League summoner level once League has been
launched under that profile. While League is running, qSwitch reads
`summoner_level` from the local Riot Client session and saves the latest value
as a plain number under `qSwitch/Levels` when the game closes and the profile is
backed up. Profiles that have never started League show no level; overwriting a
profile clears its saved level. Valorant levels are not tracked yet. Only the
numeric level is stored; the session response and tokens are never logged or
saved.

Launching closes Riot processes, swaps the selected session in, and tracks the
game until it exits. Keep qSwitch open until its backup finishes. TFT and
Valorant launch directly. League launches (and League **CHANGE ACCOUNT**) first
offer **CLIENT ONLY** to open League without creating a lobby, or ask whether to enter a Solo/Duo,
Flex, ARAM Mayhem, or Arena lobby, with two role-icon squares (primary and secondary)
on the left of the queue buttons. Clicking a role square reveals all six League
roles; choosing a role already in the other slot swaps them. **CLIENT ONLY** ignores
the matchmaking checkbox and still tracks League and backs up the account on exit. Once League is
loaded, qSwitch creates that lobby and applies the selected roles for Solo/Duo
and Flex. Check **START THE QUEUE** in that dialog to also start matchmaking; it is
unchecked by default. You still accept the ready check yourself. If queue
setup fails, tracking and backup continue and the failure is shown after the
game exits. If qSwitch is closed while a tracked game is still running and
reopened, it detects the running game and saved launch marker, resumes
tracking under that profile (including **CHANGE ACCOUNT**), and backs up when
the game exits. If the game already ended while qSwitch was closed, the
session cannot be backed up safely and qSwitch clears the marker and warns you.
The app blocks
normal window closure during operations; forced termination, Windows shutdown,
or a crash can still prevent backup. A game that has not started within three
minutes produces an error; check login prompts or updates in Riot Client.

Favourite friends with an open League party show a play button labelled with the lobby type (for example **Flex** or **Duo**) beside remove. Clicking it
launches League under the account shown below that favourite's name, waits for
the client to be ready, and joins the same party without creating a lobby or
starting matchmaking. Legacy favourites with no source account use the active
roster's account. Lobby details come from the active account's live roster and
are checked again in the launched client. If the party closes, fills, or changes
while League starts, qSwitch reports the failure and continues tracking and
backing up the account normally. The live join flow still needs manual verification.

A bottom-right **Appear as offline** switch, persisted in
`%APPDATA%\qSwitch\appear-offline.txt`, makes future launches use a
Deceive-style local proxy. When it is on, League, TFT, Valorant and
**CHANGE ACCOUNT** launches start qSwitch's in-process config and TLS chat proxy
before swapping sessions, then pass `--client-config-url` to Riot Client. The
proxy rewrites Riot's chat host, port and affinities to localhost and rewrites
the Riot Client's outgoing presence stanzas so the account appears offline (no
online status or game presence). qSwitch implements this in Rust and never
downloads or runs `Deceive.exe`. It fetches Deceive's public proxy certificate
from `https://mln.cx/deceive/localhost.pfx` over HTTPS on first use or when the
cached certificate is old, storing it under `%APPDATA%\qSwitch\Deceive`. The
proxy requires `deceive-localhost.molenzwiebel.xyz` to resolve to `127.0.0.1`.
When it does not, enabling **Appear as offline** or launching with it enabled
shows a Windows administrator prompt and qSwitch adds
`127.0.0.1 deceive-localhost.molenzwiebel.xyz` to the Windows hosts file (and
flushes DNS) automatically. Cancel the prompt to leave the hosts file unchanged
and abort before closing Riot processes or swapping `Data`; you can also switch
DNS or add the entry manually. The proxy stops when the tracked game ends. A game
already running when qSwitch reopens cannot be moved behind the proxy, so
resumed tracking only backs up the session.

The app-drawn title strip contains Minimize, Maximize/Restore and Close controls.
Drag the label area to move the window, or double-click it to maximize/restore.
The Close control uses the same operation/backup guard as normal Windows closure.
Dialogs can be dismissed with Escape or Cancel; scrim clicks cancel as well. The
account-name field shows validation errors inline, and confirmation buttons name
the action they perform.

A subtle particle field drifts behind the content and gently reacts to the mouse
cursor. It is capped at 30 FPS, pauses while the window is minimized or inactive,
and is skipped when Windows reduced motion is enabled. Set
`particles::ENABLED = false` in `src/particles.rs` to remove it entirely.

The top-right profile caption shows the app version (`SAME PLAYER · v0.4.0`). At
startup qSwitch checks the public GitHub Releases API for the latest release. If
a newer version exists, an update banner offers **Open release** (opens the
release page in the default browser) or **Later**. The check sends no profile or
session data, and failures or offline starts are ignored silently.

Profiles are stored in the user's Windows Roaming AppData under
`qSwitch/Profiles`. They contain live session credentials: keep this folder
private. qSwitch never logs or sends profile files anywhere; when Appear as
offline is on, its local proxy only forwards the Riot Client's own request
headers and chat traffic to Riot's config, GeoPas and chat hosts, matching
Deceive, and never logs those headers, bodies or presence stanzas. Interrupted
copy transactions may leave `.qswitch-txn-*` directories next to a target; these
also contain credentials. An unsuccessful replacement retains the previous
backup, and any rollback failure reports its retained directory for recovery.

Validation:

```powershell
cargo fmt --check
cargo check
cargo clippy --all-targets -- -D warnings
cargo test
```

Tests use only synthetic data in temporary folders. Live account switching and
game launches require the explicit manual verification in AGENTS.md.

`.github/workflows/ci.yml` runs the same checks on a Windows runner for pushes,
pull requests and `v*` tags. Pushing a `v*` tag also builds the release executable
and creates or updates the GitHub Release with `qswitch.exe` attached. Bump the
version in `Cargo.toml` first and push the matching tag (for example `0.4.0` and
`v0.4.0`) so the in-app update check compares versions correctly.
Add a condensed bullet-point changelog at `.github/release-notes/<tag>.md`; the
release workflow uses it as the GitHub release description.

The UI follows DESIGN.md and bundles Archivo, Inter, Instrument Serif and Geist
Mono in `assets/fonts` (SIL Open Font License 1.1; see
`LICENSES/FONTS-OFL-1.1.txt`). If font registration fails at startup, the app
falls back to Segoe UI, Georgia and Consolas.

Debug builds (`cargo run` or `target/debug/qswitch.exe`) write to the console
and `%LOCALAPPDATA%\qSwitch\Logs\debug.log`. The app shows the exact log path
in its footer. Logs append across restarts and rotate at 1 MiB, retaining
`debug.previous.log` alongside the current file.

Logs record UTC Unix timestamps in milliseconds, elapsed time, thread IDs,
account-flow actions, process shutdown attempts, session copy/swap/backup
stages, and errors. Panic logs include source location and a stack trace;
arbitrary panic payloads and third-party library messages are excluded.
Session-file contents, passwords, Riot tokens, and offline-proxy request headers/bodies/presence are
never logged. Logs may include profile names and local paths. Logging failures appear in the console
and do not abort account operations. Release builds compile logging out and
do not create these files. Existing logs remain until rotated or removed.

To watch the current debug log in PowerShell:

```powershell
Get-Content "$env:LOCALAPPDATA\qSwitch\Logs\debug.log" -Encoding UTF8 -Tail 50 -Wait
```

Text input is adapted from the GPUI 0.3.0 input example, copyright the GPUI
contributors, licensed under Apache-2.0. See LICENSES/GPUI-APACHE-2.0.txt.
