# Performance

Step 8.3 checks the testing budgets under a realistic load and keeps them in CI.

## How to run

`cargo xtask bench` builds the binaries in release and runs, in order:

1. transcript search in the database: 1 million entries (`tako-db/tests/transcript_bench.rs`);
2. terminal typing: key to frame in a real pane (`tako-app` `terminal::bench`);
3. app searches and cold start (`tako-app` `perf`): the palette and the task filter typed a
   prefix at a time over 5,000 tasks, one frame of the task board and of the list with 5,000
   tasks, spawn to first frame of the release app with a running daemon (skipped on Linux with
   no display; run it under `xvfb-run`), and ten task changes at once on a 5,000-task home,
   through the app's real connection to a real takod;
4. the daemon under load (`tako-daemon/tests/load_bench.rs`): 50 projects, 5,000 tasks with
   what a task has around it (workspaces, agents, work items, two runs, approvals),
   1,050 sessions (20 resumed live with the fake agent printing 10,000 lines each) and
   1 million transcript entries.

`TAKO_BENCH_SLACK` multiplies every time and CPU budget (CI sets 3; shared runners vary by
2 to 3 times from run to run). Memory is never loosened. `TAKO_BENCH_HOME=<dir>` keeps the
seeded home and reuses it (seeding takes about 2 minutes), so the app can be profiled against
it with `TAKO_HOME=<dir> tako-app`.

CI runs the same command in the `bench` job (Linux, Xvfb with the lavapipe Vulkan driver). A
budget miss fails the job, so a regression fails the build.

## Numbers (Linux VM, 4 cores, release, 2026-12-23)

| Budget | Plan | Measured |
| --- | --- | --- |
| Cold start to first frame | 400 ms | 93 ms median (GitHub's runner, Xvfb, software Vulkan) |
| Key to frame in a terminal pane (inside GPUI) | 8 ms p50, 16 ms p99 | 0.04 ms p50, 0.9 ms p99 (2026-12-18) |
| One frame, 5,000 tasks | 8 ms (120 Hz) | board 3.2 ms, list 1.6 ms (were about 5.3 and 2.9 ms) |
| Daemon start to ready, 50 interrupted sessions queued | 200 ms | 16 ms |
| Memory per idle session, 10,000 lines scrollback | 15 MB | 12.5 MB |
| Daemon idle CPU, 20 idle sessions | 1% | 0.83% (60 s window) |
| Local RPC p99 | 2 ms | 0.07 ms |
| Transcript search, 1M entries, over RPC (median of 5) | 50 ms | rare 0.4, common 1.1, phrase 1.1, prefix 23 ms |
| Palette per keystroke, 5,000 tasks | 16 ms (one frame) | 3.6 ms |
| Task filter per keystroke, 5,000 tasks | 16 ms (one frame) | 7.7 ms |
| Ten task changes at once, 5,000 tasks: until the app is up to date | 500 ms | 236 ms |
| The same: the window's thread, per change | 50 ms | 2.8 ms |
| Task board, 5,000 tasks, one answer (median) | 100 ms (not a plan budget) | 63 ms (was 159 ms) |
| Dashboard summary, 5,000 tasks (median) | 100 ms (not a plan budget) | 62 ms (was 184 ms) |
| Task page, 5,000 tasks (median) | 100 ms (not a plan budget) | 2.7 ms |

GitHub's ubuntu-latest runner (first `bench` job, 2026-12-18) measured: cold start 98 ms,
palette 2.5 ms and task filter 6.5 ms per keystroke, daemon ready 7 ms, 12.5 MB per session,
idle CPU 0.33%, RPC p99 0.03 ms, prefix search 20 ms, board 33 ms and dashboard 36 ms.

## What step 8.3 fixed

- The task board for 5,000 tasks (about 1.8 MB) was over the 1 MiB frame limit: takod dropped
  the answer and the app waited forever. The limit is now 16 MiB, and an answer over it comes
  back as an error.
- The orchestrator's 30 s pass took about 170 ms with 1,700 working tasks (QA re-read each
  task's work mode and prepared each query again). Work modes are looked up once per pass and
  hot statements are cached: about 90 ms.
- Each live session looked for messages to type 5 times a second with two queries. It now does
  one cheap query, and a quiet session looks once a second (new output still looks at once):
  idle CPU with 20 sessions went from 1.23% to 0.92%.
- A session relaunched long after its last heartbeat could be judged failed before its process
  started (the load test caught it). Starting again now counts as a heartbeat.
- The task filter built every card before filtering and copied each card three times: 15 ms to
  10 ms per keystroke.
- The client parsed each answer twice (an untagged enum buffers the whole message): now once.
- `daemon.stop` could close the caller's connection before its answer went out (CI caught it):
  takod now waits 200 ms before closing connections on that stop.

## What the burst budget fixed (2026-12-23)

- The app's reducer copied the whole store before every update to see whether it changed
  anything. Each update now compares only the part it replaces.
- Every activity event re-read the dashboard, the board, approvals and the finder. Events that
  come within 10 ms of each other (60 ms at most) are now read once.
- A session or agent event re-read every task for the finder; each list is now read again only
  when an event is about it.
- The dashboard's summary is re-read after events only while the Dashboard, Projects or Needs
  you is on show, and once when one of them comes back.

## What the release pass fixed (2026-12-23)

- The load test's tasks had nothing around them, so the board and the dashboard looked faster
  than they are for a real project. With workspaces, agents, runs and approvals they took 159
  and 184 ms. takod asked nine questions per task; it now reads each table once and joins them
  itself, and lets go of the database before it packs the answer.
- An answer went through a JSON tree on both sides. takod now writes these two answers straight
  from their types, and the client reads every answer straight into its type.
- Each frame of every screen looked up its key hints by comparing every binding with every
  command: a quarter of the time to draw. The keymap now keeps its hints.
- Task cards were copied three times for each key typed in the filter; they are shared now.
- The frame test timed two frames as one and checked only the faster view. It now times the
  board and the list each, and `cargo xtask bench` holds both to 8 ms in release.

## Still needs Ismail's Mac

- Cold start and key to frame on Metal at 60 Hz and 120 Hz (8 ms budget at 120 Hz); CI and
  this VM use software rendering under Xvfb.
- Nine panes at 60 fps, and app idle CPU under 1% (no fair measure without a real GPU).
- Daemon idle CPU and memory per session on macOS (the load test reads `/proc` and measures
  these on Linux only).

## Open points

- The plan asks CI to fail on a 10% regression. Shared runners vary more than that, so CI holds
  the budgets times 3 instead; a 10% guard needs a dedicated machine with stored baselines.
- Prefix searches (`migr*`) are the slowest search (about 30 ms, up to 50 ms): FTS5 merges every
  matching term. A prefix index would need the index rebuilt from the compressed bodies.
- The board and dashboard send every task in one answer (about 70 ms for 5,000). Paging or
  sending only changes would cut it if projects grow past that.
