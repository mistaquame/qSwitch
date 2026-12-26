# qSwitch

A native Windows app for saving Riot Client logins and launching League of Legends, Teamfight Tactics, or Valorant under a saved account.

Download `qswitch.exe` from [GitHub Releases](https://github.com/mistaquame/qSwitch/releases/latest).
When a new version is available, choose **Update and restart** in the app.

## Quick start

1. Sign in to Riot Client with **Stay signed in** checked. In qSwitch, choose **Add account → Save current login**, then **Save account**.
2. To add another login, choose **Add account → Log into another account**. Sign in with **Stay signed in** checked, then return to qSwitch and choose **I've signed in → Save account**.
3. Launch a game from the saved account's row. For League, choose **Client only** or a lobby. Enable **Start the queue** to start matchmaking.

Use **Favourites** to join open League parties. **Appear as offline** hides your Riot presence and may prompt for administrator access on first use.

Keep qSwitch open until the session backup finishes. Riot Client's **Sign Out** revokes saved sessions. Keep `%APPDATA%\qSwitch\Profiles` private because it contains live credentials.

## Build from source

Run `cargo run` for development or `cargo build --release --locked` to build `target/release/qswitch.exe`.

See the [developer guide](AGENTS.md), [design guide](DESIGN.md), and [licenses](LICENSES/).
