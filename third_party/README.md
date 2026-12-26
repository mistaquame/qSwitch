# third_party

Vendored crates with a small local patch (Apache-2.0, see `LICENSE-APACHE` in each crate).

## gpui_platform_windows 0.3.0

Wired in with `[patch.crates-io]` in the root `Cargo.toml`.

Upstream (`src/platform.rs::begin_vsync_thread`) runs a `VSyncProvider` thread that calls
`DwmFlush()` and invalidates every window on every display refresh, even while the app is idle,
unfocused or minimized. That keeps the DWM compositor busy at the full refresh rate for the whole
lifetime of qSwitch, which on some machines stutters video playback (YouTube, Reels, Discord
streams) in other Chromium-based apps, and can peg a core while the display is off.

The patch makes frames demand-driven, the way GPUI already supports on the web backend:

- `src/vsync.rs`: `FrameDemand` (mutex + condvar shared with the vsync thread) and
  `WindowFrameRequest` (one window's outstanding frame request).
- `src/window.rs`: implements `PlatformWindow::frame_waker` and `schedule_frame`; gpui calls them
  when the window becomes dirty, queues next-frame callbacks or needs a follow-up frame.
- `src/platform.rs`: the `VSyncProvider` thread parks on `FrameDemand` (100 ms timeout only so a
  stop request, lost device or presentability change is noticed) and invalidates only windows
  that requested a frame. The first frame after idle is invalidated immediately; later frames are
  paced with `DwmFlush`.
- `src/events.rs`: validates the current paint region before drawing so a new worker invalidation during a draw cannot be erased at its end; a synthetic Win32 regression test covers this ordering. Requests a frame where upstream relied on the unconditional re-invalidation
  (deferred re-entrant draw, restore from minimized, touchpad Direct Manipulation gestures).
- `src/direct_manipulation.rs`: `needs_frames()` for running gestures/inertia.

Drop this patch when `gpui_platform_windows` makes its vsync thread demand-driven upstream
(`zed-industries/gpui#191`); then remove the crate directory and `[patch.crates-io]`.

Verify the vendored backend separately with `cargo test -p gpui_platform_windows --lib -- --skip platform::tests::test_clipboard`; the root app tests do not run dependency tests.
The upstream clipboard integration test is excluded because it mutates the system clipboard and can race desktop clipboard managers; all rendering and frame-demand tests remain enabled.
