# CLI walkthrough: the CSV export story

This walks one task from your request to a merged, verified change with only the daemon and
the `tako` CLI, no app. It is the data model's CSV export example, and the same story runs
headless in CI as `cargo xtask e2e csv_export` (tests/e2e/csv_export.toml), with scripted fake
agents in place of real CLIs.

The cast: a Shop project with two repos, `be` (the reports API) and `fe` (the reports page).
Atlas plans, Nova leads and builds the backend, Orion builds the frontend, Vega tests and Lyra
reviews.

## 1. Set up the project (you)

```sh
takod &                                   # or let the app start it
tako project create name=Shop key_prefix=SHOP
tako workspace add --project SHOP --name Backend --short-code be \
    --description "Rust reports API" ~/code/shop-api
tako workspace add --project SHOP --name Frontend --short-code fe \
    --description "React reports page" ~/code/shop-web
tako config import team.toml              # CLI adapters and the five agents
tako config set verify.command "cargo test" --workspace be
tako config set verify.command "npm test" --workspace fe
```

`team.toml` holds `[[cli_adapter]]` and `[[agent]]` tables; the `[files]` table in
tests/e2e/csv_export.toml has a complete one. `verify.command` is run as argv, never through a shell, in a merged checkout before
anything lands.

## 2. Ask (you)

```sh
tako task new --project SHOP "Add CSV export to the reports page"
```

The task is `SHOP-1`, in `backlog`. Tako starts the planner's intake session (`atlas@SHOP-1`).

## 3. Intake (Atlas)

Atlas turns the goal into a task you can check:

```sh
tako task update --title "CSV export on the reports page" --priority 1 \
    --scope "..." --criteria-file criteria.md --dod "..." --risks "large reports"
tako done "SHOP-1 is ready to plan"
```

With `automation.auto_queue` on, SHOP-1 is queued and planning starts (`atlas@SHOP-1.plan`).

## 4. Plan (Atlas)

```sh
tako task workspace add be
tako task workspace add fe
tako assign nova --workspace be --lead
tako assign orion --workspace fe
tako assign vega --workspace be --role tester
tako assign lyra --workspace be --role reviewer
tako work add "CSV export endpoint" --kind implement --workspace be --assign nova
tako work add "Export button on the reports page" --kind implement --workspace fe \
    --assign orion --after w1
tako work add "Test the CSV export" --kind test --workspace be --assign vega --after w2
tako work add "Review the CSV export" --kind review --workspace be --assign lyra --after w3
tako done "Planned"
```

Tako creates the task branch and each agent's worktree, moves SHOP-1 to `in_progress` and starts
a session per assignment (`nova@SHOP-1.be`, `orion@SHOP-1.fe`, ...).

## 5. Build (Nova, Orion)

```sh
tako work start w1    # Nova
# ... edits, git commit ...
tako work done w1 "Endpoint added"
tako done "Endpoint ready"
```

Finishing w1 unblocks w2, and Orion gets a note. If Orion's CLI crashes, Tako resumes it with
the adapter's resume command. If the daemon restarts (`tako daemon restart`, an update or a
reboot), sessions that were working resume on their own.

## 6. Test and review (Vega, Lyra)

When every implement item is done, SHOP-1 moves to `testing` and Vega is told:

```sh
tako check fail --kind test "The empty report has no header row" \
    --criteria-file results.json --details-file details.md
```

A failed check starts iteration 2: SHOP-1 goes back to `in_progress`, Nova gets a fix item and
Vega and Lyra get re-check items. After the fix:

```sh
tako check pass --kind test "Every acceptance criterion passes"   # Vega
tako check pass --kind review "Small, clear and tested"           # Lyra
```

## 7. Approve (Nova, then you)

With every required check passed, the lead is asked for a summary:

```sh
tako approval work "CSV export is ready" --body-file summary.md   # Nova
```

SHOP-1 is `awaiting_approval`. You approve it in the app's Approvals view (over RPC,
`approval.decide`; a user CLI for approvals comes later). With `automation.auto_merge` on, this
step is skipped.

## 8. Deliver (Tako)

Tako merges each agent's branch into the task branch, merges the task branch into each
workspace's default branch in a scratch worktree, runs `verify.command` there and records a
`final_verification` check. Only when every workspace verified do the default branches move.
SHOP-1 is `done`, its workspaces are `merged`, its sessions complete and its assignments close.
A conflict or a failed verification blocks the task with a failure approval and leaves every
default branch as it was.

## Watching it

```sh
tako log SHOP-1          # what the task's agents said and did
```

The app (phase 6) shows the board, the sessions and the approvals live.
