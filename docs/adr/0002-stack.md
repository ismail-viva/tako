# 2. Stack: GPUI app over Tako's own Rust daemon

Date: 2026-12-13

## Status

Accepted. Measured on a Linux VM and on the macOS, Linux and Windows CI runners; numbers from Ismail's Mac (the reference laptop) are still to be added before phase 3, see "Not measured yet".

## Context

Tako's hardest UI parts are a keyboard-driven native app with long lists and several live terminal panes streaming agent output at once. Before anything is built on a stack, step 0.2 proves it with a throwaway spike and measures it against the plan's budgets:

| Budget | Target |
| --- | --- |
| App cold start to first frame | under 400 ms on a recent laptop |
| Key press to frame | under 16 ms, 8 ms on 120 Hz displays |
| Terminal panes | 9 panes streaming output at 60 fps |

Ismail chose the stack on 2026-12-13: a GPUI app over Tako's own Rust tokio daemon, with portable-pty and alacritty_terminal for terminals.

## Decision

- **UI:** GPUI, pinned to exactly `gpui = "=0.3.0"` and `gpui_platform = "=0.3.0"` from crates.io (Apache-2.0, released in lockstep). Pinned in `[workspace.dependencies]`; upgrades are deliberate, in their own commit, with the spike re-run. Default features are off; we enable `font-kit`, `wayland`, `x11` and (gpui only) `windows-manifest`. The spike also enables gpui's `profiler` feature for frame histograms; the real app decides that in step 6.1.
- **Terminals:** `portable-pty = "0.9"` (ConPTY on Windows) and `alacritty_terminal = "0.26"` for the grid and escape parsing. A reader thread parses PTY output straight into a shared `Term` and wakes the UI at most once per frame; the UI paints from a snapshot taken under the lock.
- **Toolchain:** Rust 1.100.1 is unchanged. GPUI 0.3.0 builds on it; no bump was needed.
- **Licenses:** GPUI pulls in three MPL-2.0 crates (`cbindgen` at build time on macOS, `dwrote` on Windows, `option-ext` under `dirs`). MPL is file-level copyleft and we do not modify those files, so deny.toml allows MPL-2.0 for exactly those three crates by name instead of allowing it globally. No git sources: `allow-git` stays empty.
- **Build requirements:** Linux needs `libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libfreetype-dev libfontconfig-dev` (added to the ubuntu CI job; Wayland and Vulkan are loaded at runtime). macOS compiles Metal shaders with `xcrun metal`, which needs full Xcode; on a Mac with only the Command Line Tools, build the spike with `--features runtime-shaders` (slower cold start). Windows compiles shaders with `fxc.exe` from the Windows SDK.

The spike lived in `spikes/stack-spike`, with `.github/workflows/spike.yml` to run its measurements on the three CI runners on demand. Both were removed on 2026-12-21 once the stack was settled; the numbers below are kept. To run the spike again, restore it from git history: commit dfda5b9 is the last one that has it (`git checkout dfda5b9 -- spikes .github/workflows/spike.yml`, and add `"spikes/*"` back to the workspace members).

## Measurements

### Method

- `stack-spike --cold-start 10` spawns the release binary 10 times and times process spawn to the end of the first painted frame (the binary prints the moment its first frame is drawn, then exits).
- `stack-spike --bench` runs a scripted session in one window: 40 Down keys on the 10,000-row list, 40 letters typed into the shell, then a command that prints about 100 MB of text (`yes ... | head -n 1500000`; on Windows a `for /L` loop). Keys are dispatched through GPUI's own keystroke path (`Window::dispatch_keystroke`), so the OS input pipeline before GPUI is not included. "Key to frame" is the time from dispatch to the end of the paint of the first frame that shows the result (the list selection, or the shell's echo of the letter). GPUI's own profiler histograms (draw duration, dirty-to-present, input-to-present) are printed alongside.
- Release build. The spike's terminal is one pane of about 100x30 cells.

### Linux (measured 2026-12-13)

Machine: cloud VM, Intel Xeon 2.1 GHz, 4 vCPU, 15 GB RAM, no GPU. Display: Xvfb 1600x1000 with Mesa lavapipe (software Vulkan). This is a much slower graphics path than any laptop; the refresh rate is unknown to GPUI, which paces frames at about 16 ms.

| Measure | Result | Budget | Verdict |
| --- | --- | --- | --- |
| Cold start, spawn to first frame (10 runs) | p50 147 ms, max 234 ms | under 400 ms | within budget |
| Key to frame, terminal echo (5 runs x 40 keys) | p50 7.6 to 11.7 ms; p95 14.7 to 17.1 ms; p99 16.2 to 19.7 ms | under 16 ms | p50 within; p95/p99 at the line (watch item) |
| Key to frame, list selection (5 runs x 40 keys) | p50 8.8 to 9.7 ms; p95 15.7 to 16.6 ms; p99 16.6 to 18.9 ms | under 16 ms | p50 within; p95/p99 at the line (watch item) |
| Frame rate while one pane streams | 58.1 to 60.2 fps while parsing 31 to 44 MB/s (three 0.8 s streams of 25 MB, then two 2.5 s streams of 100 MB at 59.3 and 60.0 fps) | 60 fps per pane | within budget for one pane |
| GPUI draw time per frame (CPU) | p50 about 1.0 ms, p95 1.8 to 3.1 ms, max 8.1 ms | (part of the 16 ms) | plenty of headroom |
| Key to parsed echo (PTY round trip, before drawing) | p50 0.2 ms; p99 1.3 to 3.0 ms in the three runs where it was recorded | (part of the 16 ms) | negligible |

Reading: the CPU work per frame is about 1 ms, and key-to-frame is dominated by waiting for the next ~16 ms frame tick on this display. The p95/p99 key-to-frame values sit right at 16 ms because a key that lands just after a tick waits almost a full frame. On a real display with vsync the same pacing applies, so 16 ms at 60 Hz holds only if input is handled in the same frame it arrives; the 8 ms target on 120 Hz displays is the one to confirm on a Mac. This is recorded as a watch item, not a miss, because the measurement setup (software rendering, no real refresh source) is not the reference machine.

Visual check under Xvfb with real X key input (xdotool): sidebar, list, live shell with colored `ls` output and cursor render correctly in light and dark, and ctrl-alt-t switches themes while the terminal has focus.

### CI runners (measured 2026-12-13)

The `spike` workflow ran the same release binary on GitHub's hosted runners: [run 49091590188](https://github.com/ismail-viva/tako/actions/runs/49091590188) and, after fixing the Windows stream command, [run 49092508673](https://github.com/ismail-viva/tako/actions/runs/49092508673). The runners are virtual machines without a real GPU (macOS uses paravirtual Metal; Linux runs Xvfb with software Vulkan), so these numbers show the spike runs on all three OSes and give a rough shape, not laptop performance. Two runs each:

| Measure | macOS runner | Windows runner | Linux runner | Budget |
| --- | --- | --- | --- | --- |
| Cold start p50 / max (10 runs) | 425 to 604 ms / 1,751 to 1,777 ms | 74 to 92 ms / 80 to 105 ms | 109 to 137 ms / 317 to 1,574 ms | under 400 ms |
| Key to frame, terminal p50 / p95 | 8.1 to 12.3 / 17.5 to 18.5 ms | 1.1 to 16.6 / 17.0 to 31.9 ms | 9.3 to 13.5 / 12.8 to 16.5 ms | under 16 ms |
| Key to frame, list p50 / p95 | 9.6 / 17.5 to 17.9 ms | 1.1 to 16.2 / 16.7 to 17.0 ms | 8.1 to 8.6 / 15.3 to 15.5 ms | under 16 ms |
| One pane streaming | 59.0 to 60.0 fps | 56.6 fps (second run) | 61.2 to 62.5 fps | 60 fps |
| GPUI draw time p50 / p95 | 1.0 to 1.2 / 1.9 to 10.7 ms | 0.7 to 1.3 / 0.8 to 1.5 ms | 0.8 to 1.3 / 1.2 to 1.7 ms | (part of the 16 ms) |

Notes on the runner numbers:

- **macOS cold start is over budget on the runner** (p50 425 and 604 ms; the first launch of each run takes about 1.75 s, which includes loading Metal shaders and fonts into a cold VM). This is a possible budget miss that must be checked on a real Mac before phase 3.
- **Key to frame p95 is 16.7 to 18.5 ms on the macOS and Windows runners** (31.9 ms once on Windows, where the terminal echo sometimes waited two frames through ConPTY) and 12.8 to 16.5 ms on the Linux runner. Draw time is about 1 ms, so this is frame pacing, not slow drawing: a key that arrives just after a 60 Hz frame waits for the next one. The same pattern shows on the Linux VM. This is a possible budget miss to confirm on a real Mac.
- The Windows stream uses a `cmd.exe` `for /L` loop, which prints only about 1.3 MB/s, so the 30-second cap ended it after about 38 MB; frames stayed at 56.6 fps throughout with draw p95 1.5 ms. In the first run the stream did not start (the bench cleared the line with ctrl-U, which cmd.exe ignores), so that run's Windows stream numbers are absent; the bench now uses Escape on Windows.

### Not measured yet

- **A real Mac and a real Windows laptop.** The build session has no Mac or Windows display; macOS and Windows were measured only on CI runners (above). The spike has since been removed (see Decision); to get these numbers, restore it from commit dfda5b9, run it on Ismail's Mac (the reference machine) and add the numbers to this ADR:
  1. `cargo run --release -p stack-spike -- --cold-start 10` (add `--features runtime-shaders` only if `xcrun metal` is missing)
  2. `cargo run --release -p stack-spike -- --bench` with the window left in front, on the built-in display (120 Hz ProMotion if present) and, if available, a 60 Hz external display
  3. By hand: type in the shell, run `vim` and `htop`, resize the window, switch theme with ctrl-alt-t, scroll the list fast with Down held; note anything that feels slow or draws wrong.
  The `spike` workflow that repeated the runner numbers on demand was removed with the spike.
- **OS input path.** Synthetic dispatch skips the OS event queue; real key-to-glass latency needs a camera or the manual check above.
- **9 panes streaming at 60 fps.** The spike has one pane by scope. One pane uses about 1 ms of draw time per frame, which suggests headroom, but this budget is first measured for real in step 3.1 (load test with 10 sessions) and step 7.6 (terminal pane), and gated in 8.3.
- **Idle CPU, memory per session, RPC round trip, transcript search.** Not part of this spike; they belong to steps 2.x, 3.x and 8.3.

## Consequences

- Phases 3, 6 and 7 build on GPUI 0.3.0, portable-pty 0.9 and alacritty_terminal 0.26. Don't add another UI or terminal framework.
- Linux CI installs five X11/font dev packages; developers on Linux need the same.
- Two budgets are at risk and are raised with Ismail before phase 3: cold start (over 400 ms on the macOS runner) and key to frame (p95 about 17 to 18.5 ms on the macOS and Windows runners, 15 to 17 ms on the Linux VM). Before step 3.1 the Mac numbers must be added here. If the Mac's cold start p50 is over 400 ms, or key-to-frame p95 is over 16 ms at 60 Hz (8 ms at 120 Hz), Ismail decides whether to change the budget or plan the work (for example, handling input before the next frame is scheduled, or warming shaders at install) before phase 3.
- GPUI is pre-1.0 and changes between releases; pinning one exact version keeps every step on the same API, at the cost of deliberate upgrade work later.
- Lessons for step 7.6: wake the UI at most once per frame from the PTY reader; record frame probes in paint, not in `on_next_frame` (which runs one frame late); GPUI throttles inactive windows to about 30 fps by default (`WindowOptions::inactive_frame_interval`); `Window::dispatch_keystroke` must not be called from inside an entity update.
