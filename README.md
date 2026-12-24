# qSwitch

A native Windows app for saving Riot Client sessions and launching League or
Valorant under a saved account. Built with Rust 2024 and GPUI 0.3.x.

Run `cargo run` from this folder. Build a distributable executable with
`cargo build --release`; the result is `target/release/qswitch.exe`.
The project pins Rust 1.100.0 because the latest published GPUI uses APIs
that are unstable on 1.98.1. Rustup installs the project toolchain without
changing your global default. Cargo.lock records the resolved dependencies.

Log into Riot Client with **Stay signed in** checked, then choose **Add profile**.
Use **Prepare for new account** to open a fresh local login before saving another
account. Do not use Riot's **Sign Out** action: it revokes the saved token.

Launching closes Riot processes, swaps the selected session in, and tracks the
game until it exits. Keep qSwitch open until its backup finishes. The app blocks
normal window closure during operations; forced termination, Windows shutdown,
or a crash can still prevent backup. A game that has not started within three
minutes produces an error; check login prompts or updates in Riot Client.

Profiles are stored in the user's Windows Roaming AppData under
`qSwitch/Profiles`. They contain live session credentials: keep this folder
private. No session data is sent over the network by qSwitch. Interrupted copy
transactions may leave `.qswitch-txn-*` directories next to a target; these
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
The UI follows DESIGN.md using its permitted Segoe UI and Consolas fallbacks.

Text input is adapted from the GPUI 0.3.0 input example, copyright the GPUI
contributors, licensed under Apache-2.0. See LICENSES/GPUI-APACHE-2.0.txt.
