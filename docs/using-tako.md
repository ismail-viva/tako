# Using Tako

Tako runs a team of coding agents (Claude Code, Codex, Gemini and others) on your tasks. You
describe what you want, the Writer turns it into a complete task, the Lead plans it, developers
build it in its own git worktrees, tester and reviewer agents check it, and you approve before
anything is merged.

Three parts work together:

- `takod`, the daemon. It owns every agent's terminal session and the SQLite database, and
  keeps running when the app is closed.
- `tako`, the CLI. You use it to set up projects; agents use it to report back.
- The Tako app, the desktop window this guide is about. It starts `takod` if it isn't running.

The screenshots below are from a real run of the app against `takod`, with Tako's scripted test
agents playing the team (that is why several tasks share one title). The Usage ones show made-up
sample work.

## Get started

[Install Tako](../README.md#install), or build it from source (Rust stable, see
rust-toolchain.toml) and start the app:

```sh
cargo build --release
./target/release/tako-app
```

Set up a project and its repos with the CLI (see [the CLI](cli.md) for the whole setup):

```sh
tako project create name=Shop key_prefix=SHOP
tako workspace add --project SHOP --name Backend --short-code be ~/code/shop-api
tako config import team.toml      # your agent CLIs and agents
tako task new --project SHOP "Add CSV export to the reports page"
```

## Dashboard

![Dashboard](screenshots/dashboard.png)

The Dashboard (Ctrl+1) is the overview of the current project. Four tiles come first: what needs
you and how long it has waited, the tasks running against the project's slots, the tasks done this
week with how long one usually takes, and today's tokens against yesterday's until the same time.

Under them, on the left:

- **Needs you:** every decision, longest wait first. The selected one shows its answers and
  buttons, so you can decide without leaving the page. A task that is blocked is listed too.
- **In progress:** each running task with its agents, and every workspace's stage and progress.
- **Up next:** the queue, with what starts next and what waits for another task.

On the right:

- **Last 7 days:** agent time (running, waiting for you and idle) or tokens for each day. Point at
  a day, or pick it with h and l, to read its numbers. m switches between time and tokens.
- **Where tasks stand:** how many tasks wait for you, run, are queued, are in the inbox or backlog,
  or were done this week.
- **Finished lately:** the last tasks done, with how long each took from created to done.

| Key | What it does |
|---|---|
| j k, 0 $ | Move over the decisions and the tasks; first and last |
| Enter | Open the selected task |
| a c x | Approve or answer, ask for changes, deny, as the buttons say |
| 1 to 9 | Pick an option of the selected question |
| h l | The day before or after in the chart |
| m | Agent time or tokens |
| A | Only active tasks: hides Up next and Finished lately |
| w | Watch the selected task's agents |

A decision that needs words from you, like asking for changes, opens in Needs you.

The side panel lists the agents by what they are doing, ringed in that status's colour, and the
latest activity. In a window narrower than 1440 px it folds to the agents' faces; its button or
Ctrl+Alt+B opens it.

## The which-key panel

With the Vim preset, Space opens a panel of the keys that work next. It follows the screen: the
screen's own keys come first and do what the panel says, so in Projects Space n adds a project. An
app-wide key that the screen also uses moves to its capital there (in Projects e edits and E opens
Activity), and the Panes keys show only on Sessions.

Some letters mean the same on every screen: `a` approves and nothing else, `x` rejects or removes
(archives, deletes) and nothing else, `n` makes something new or writes a note, `t` attaches to a
task's agents (on Projects it goes to the next tab) and `S` opens its terminals. Whatever stops or
throws away work asks first. The keys the status bar, the buttons and the command palette show are
the ones in Settings, Keybindings, so they follow when you move one.

## Moving around

In every list, row, board and tab strip, h, j, k and l go round: after the last item comes the
first, and before the first comes the last. In Watch mode j and k scroll, and go round from the
last entry to the first.

0 goes to the first item and $ to the last, on every screen with a list; on the Mac preset, Home and
End do. In Watch mode they are the first and last entry, and g g and G do the same; in Sessions the
first and last session, and on the task board the first and last card of the column. In a text field,
and in Insert mode, they are typed as usual.

### Between the parts of a screen

Ctrl+H, Ctrl+J, Ctrl+K and Ctrl+L move the keys left, down, up and right between the parts of the
window: the sidebar, a screen's list and what it shows, the session cards, buttons and panes, and
the side panel. Past the edge they go on from the other side. A ring shows the part you are in, and
a click ends it.

| In | Keys |
| --- | --- |
| The sidebar | j, k and Enter open a screen; Esc goes back |
| A list | j, k pick an item |
| What a list shows | j, k scroll it, or move in its own list |
| A session's pane | j, k scroll it; Enter or i types to the agent |
| The side panel | j, k pick a task or agent named there and Enter opens it; Esc goes back |

In Insert mode every key still goes to the agent: press Ctrl+Space first. Ctrl+P opens the command
palette (on a Mac Cmd+K does too).

## Opening what you see

Every task, agent and session named on a screen can be opened from there: a card, a row, an avatar,
a dependency, a line of recent activity. The first click selects it and shows a ring around it; a
second click, or Enter, opens it. A task opens in its detail view and an agent opens its session. A
session that has ended opens on Sessions in Watch mode.

## Selecting and copying text

Drag the mouse over any text, on any screen, to select it; it is copied as soon as you let go
("Copied" shows). A selection can run across several fields, and a shortened text copies in full
when you select to its end. A drag never counts as a click on what is under it. The labels of
buttons, menus and the sidebar can't be selected, and dragging a card in Ready still moves it: open
the task to copy its text.

## Writing in your own editor

Press Ctrl+G (also on a Mac) in any text field, from a task's goal to a search box, to open its
text in your editor. Save and quit, and the text is back in the field.

A terminal editor such as nvim opens in a panel inside Tako and gets every key, Esc and Ctrl+Space
included; copy and paste are Ctrl+Shift+C and Ctrl+Shift+V (Cmd+C and Cmd+V on a Mac). Close, on the
panel, ends the editor without quitting it: the text goes back as you last saved it.

An editor with its own window, such as VS Code or Zed, opens there while Tako waits. Esc in Tako stops
waiting: text you save after that still goes back while the field is as it was, else to the
clipboard.

The editor is `$EDITOR`, else `$VISUAL`, else `$TAKO_EDITOR`, else the first of zed, cursor, code,
subl, nvim, vim and nano on your PATH. Tako adds the wait flag of the common editors with a window of
their own (`code` runs as `code --wait`); for another that goes to the background, put its flag in
`$EDITOR`. Tako reads these variables from the session it was started in, so set them where your
desktop session does, not only in your shell's startup file.

If the editor can't start, or closes with an error (`:cq` in Vim), the field keeps its text and Tako
says why. In Sessions, Insert mode sends Ctrl+G to the agent like every other key.

## Tasks

![Tasks board](screenshots/tasks.png)

Tasks (Ctrl+3) shows every task in one of seven columns: Inbox, Backlog, Ready, In Progress,
Awaiting Approval, Blocked and Done. An eighth, Archived, shows when you turn archived items on
(see below; it holds the last week's). Workflow stages
never become columns: each card shows its type icon, one chip per workspace with that
workspace's stage and a progress line, the overall progress bar, and flags for AI decisions (AI),
a task it waits for (lock) and a question for you (?). The Filters menu narrows by type,
workspace, priority, label, source and agent. Each column is tinted in its stage's colour. The current one has its name
on a filled pill, a bar along its top and an outline; h and l go to the next column that has tasks, past the empty ones. Switch between Board and List with v, filter with
/, and drag queued cards in Ready (or use the queue keys) to change what starts next. Ctrl+N (Cmd+N on a Mac,
or Space n) opens the New task form in place of the current screen; Ctrl+Enter creates the task.

### Archived items

Archived tasks, projects, agents, workflows, task types, agent CLIs and prompt templates are
hidden. Space . or Ctrl+Shift+A (Shift+Cmd+A on a Mac) shows or hides them all; they are hidden again when Tako
restarts. Press x on a selected item to archive it (asks first: Enter confirms, Esc cancels), or on
an archived one to bring it back at once. On the Mac preset, tasks use Cmd+Backspace instead of x;
on a task's own screen the Vim preset uses D.

A task that was done comes back to Done, any other to Backlog. A task agents are working on can't
be archived. Built-in task types and workflow templates, and the active prompt template of each
kind, can't be archived either.

![Tasks board, in Tako Light](screenshots/tasks-light.png)

## Inbox

![Inbox: reviewing a written task](screenshots/inbox.png)

New workflow tasks (from a source or quick capture) wait in the Inbox, under Tasks in the
sidebar, until you review them. The list shows each task's type, source and where it stands:
Analysing while it is being written, Ready to review, or Needs info when it has a question only you
can answer. The review card on the right shows what was written: description, type, priority, acceptance
criteria, open questions and, per workspace, why it was picked, the workflow it resolves to and
the stage agents. Each value carries a chip saying where it came from: AI (hover for the
reason), Inherited (and from which level) or Override (your change). Press a to approve the task
to Ready, b to send it to Backlog, x to reject it or d to archive it as a duplicate (both ask
first: Enter confirms, Esc cancels), Shift+W to have it rewritten, and Enter to open it. Shift+W
opens the Writer's terminal: the first time it starts writing the task, and later it is the same
session with its conversation, where you press i and type what to change. The same key works on a
task's own screen until it starts.

The Writer picks the type, priority, workspaces and workflow from your words and the code. What you
set yourself, in New task or with e, is kept.

Press e (or Edit) to change the task's setup in a sheet: its type, priority and, per workspace,
the workflow, the workspace it waits for and its agents by role. Move with j and k, change a
value with ← and → (it saves at once and counts as your decision over the Writer's), and press
Backspace on an Override to reset it: the type and priority go back to the Writer's and the workflow
back to the one it inherits. Your pick of workflow is a task-level choice and never changes the
shared workflow.

![Task detail](screenshots/task-detail.png)

Enter opens a task: its goal, scope, acceptance criteria, definition of done and dependencies,
with who is doing what. a attaches to its running agents
(see Sessions), s opens terminals
in its workspaces, o shows that worktree in Finder (File Explorer, or your file manager), e opens it
in your editor and Esc goes back. The editor is `$TAKO_EDITOR` if you set it (for example
`code --wait`), else the first of zed, cursor, code, subl or idea on your PATH.

A task has five tabs: Overview (1), Run (2), Delivery (3, or d), Git (4) and Activity (5). A bar above them
says what waits for you, and n goes to it.

- **Overview**: the goal, acceptance criteria (ticked from the newest checks), check results,
  handoffs and notes, with each workspace's progress at the side. m shows the task's Markdown source.
- **Run**: the graph of the run's profile, one lane per workspace, with a group's stages in one
  frame and every path between stages, the ones that send work back included. Click a stage, or move
  with h, j, k and l, to read it beside the graph: its agent, model, times, commits, the files it
  changed, its checks, output, the handoff note it got and, with i, everything it received.
- **Delivery**: the same graph for changes ready, merge approval, merge, deploy, release, cleanup
  and complete.
- **Git**: each workspace's branch, with the branch and commit it started from, how far that branch
  has moved on since, and every commit of the task: who made it in which stage, its message, files
  and changed lines. Work that isn't committed yet is on top, and a commit that was amended or
  rebased away stays in the list, struck through.
- **Activity**: who did what, newest first; f filters it to work, checks or decisions.

| Key | On the graph |
| --- | --- |
| h j k l | The nearest stage that way |
| 0 and $ | The first and the last stage |
| [ and ] | The run before or after |
| { and } | The stage's attempt before or after |
| J and K | Scroll the details |
| v | Turn the graph: down or across |
| + and -, z | Zoom, and fit the graph to the window |
| r | Retry the stage |
| Shift+R | Give it to another agent |
| > | Skip an optional stage (asks first) |
| u | Resume a blocked track |
| a and x | Approve a stage that waits for you, or send it back (asks first) |
| i | Show the prompt the stage got |

![The Git tab](screenshots/task-git.png)

| Key | On the Git tab |
| --- | --- |
| j and k | The next and the previous commit |
| h and l | One workspace, or all of them |
| J and K | The commit's next and previous file |
| Enter | Show or hide the file's changed lines |
| y and Shift+Y | Copy the commit's hash, or the branch's name |
| g | Go to the stage that made the commit |
| o | Show the worktree in your file manager |

Tako asks first when a retry, a new agent or a skip would stop an attempt that is still running. The
files of a running stage are read again while it works, so the list grows as the agent edits. The commits are read again then too.

Colors come from your theme: green passed, red failed, orange waits for you, blue is running.
Markdown shows words like PASS and FAIL, task keys and priorities as pills, and notes such as
`> [!WARNING]` as colored boxes.

## Needs you

![Needs you](screenshots/needs-you.png)

Needs you (Ctrl+2) shows everything waiting on you in every project, in sections (archived
projects stay out until you bring them back):

- **Blockers:** an agent can't go on without your help.
- **Permissions:** an agent's CLI asks before it does something. The card shows what.
- **Questions:** an agent wants an answer, often with suggestions to pick from.
- **Approvals:** workflow stages that wait for you (Human Approval) and merges.
- **Stuck tasks:** no agent asked, but the task can't go on. Open it to retry or resume.

In a section, tasks of priority P0 come first with an **Urgent** tag, then what waited longest.
Yellow is pending, red is blocked, and a wait of over an hour is orange. The chips on top show how
many there are of each kind and filter the list; the project menu shows one project. The sidebar
badge and the Go menu count the requests, without stuck tasks.

Every card has its own buttons, so one click decides it. Select a card to see all of it: the full
text, the terminal of a permission prompt, the task and how far it is, and what your decision
does. With the keyboard, pick a card with j and k:

| Key | Does |
| --- | --- |
| a | Approve, allow once, or send your answer or guidance |
| c | Ask for changes (write feedback first), or acknowledge a blocker |
| x | Reject (asks first) or deny |
| 1, 2 | Use one of the agent's suggested answers |
| n | Write feedback or an answer (Enter stops, Ctrl+Enter sends) |
| Enter | Open the task |

Your decision goes to the agent that asked, and it carries on. Rejecting a merge archives its
task, so Tako asks first.

What you decide stays in its place as one line until you leave the page:

![Decided on the page](screenshots/needs-approved.png)

**Decided** lists the requests decided before, newest first, with what you wrote. It is only for
reading.

In a narrow window the sidebar shrinks to icons, then the list and the details take turns: click a
card for its details and press Esc to go back. In a very narrow one the button beside the title
(or Ctrl+B) opens the sidebar.

## Sessions

![Three agents side by side, one in Insert mode](screenshots/sessions-split.png)

Every agent runs in its own terminal. The Sessions screen (Ctrl+4) lists the sessions by task
and agent, with their status, at the top. Open several and they share the screen side by side;
Tako keeps the panes and their layout when you quit and opens them again next time.

Click a session's card to select it, tick its checkbox to add or remove its pane, and double-click
it to open it alone.

When an agent has had more than one session, because the last one ended or its conversation was
cleared, its earlier sessions are tabs above its terminal. The current one is open and carries a dot
in its status color. An earlier tab shows what that session did, in Watch mode; click the current tab
to come back to the terminal. Tako notices a cleared conversation by the agent CLI's Clear setting
(Settings, Agent CLIs), which only Claude Code has set by default.

An attached pane is a real terminal with two modes, shown at its bottom left:

- **Normal**: keys are Tako's (the table below). Nothing you press reaches the agent.
- **Insert** (i): every key goes to the agent's CLI, Esc, Tab, Ctrl+C and Ctrl+K included, and
  Tako's shortcuts are off. Ctrl+Space goes back to Normal. Copy and paste stay the terminal's:
  Ctrl+Shift+C and Ctrl+Shift+V (Cmd+C and Cmd+V on a Mac).

### Attach to a task's agents

Press t on a task (Tasks or Task detail), or click Attach in its detail. One running agent opens
at once. With more, Tako asks which: all are selected, Space or a click changes one, * all or
none, and Enter opens them side by side. Panes of other tasks detach (their agents go on). w asks
the same way for Watch mode.

Attach only opens agents' own CLI sessions. A running agent shows as it is; a stopped one, which
the list also offers but doesn't select, starts its CLI again with its earlier conversation
(`claude --resume` and the like), so the transcript is there. With no agent running, Tako says so
and offers the stopped ones.

![The agent picker](screenshots/attach-picker.png)

### Attach and Watch

w, or the Watch button, switches the agents on screen to Watch: the same panes, layout, focus and
sessions, now read-only. The agents get no keys and no clicks, so you can scroll, search and select
without touching their work. w again, or Attach, gives you the keys back. Your own terminals stay as
they are; W switches only the focused pane.

A session that isn't running shows its last screen. Press w, W or the Watch button, or scroll up, to
read everything it did (Watch mode, below), without resuming it. w goes back.

![Two agents in Watch mode](screenshots/sessions-watch.png)

### Terminals

A terminal is your own shell in a workspace of the task: no agent uses it. Press S on a task or on
Sessions, or click Terminal. With one workspace it opens at once; with more, Tako lists them all
selected, and the ones you keep open side by side, like sessions.

![Picking workspaces](screenshots/terminals-picker.png)

![A terminal in each of two workspaces](screenshots/terminals.png)

Each opens in the task's worktree, or in the repo while the task has none yet. x closes the pane
and leaves the shell running for the next time; `exit` or s ends it. The shells also end when
takod stops, and when a finished task's worktrees are removed. a goes back to the task's agents.

### Keys

| Key | Does |
| --- | --- |
| t, S | The task's agents, or its terminals |
| h, l | Previous or next session card (Left and Right on the Mac preset) |
| j, k | Jump between the session cards and the Attach, Watch and Terminal buttons, where h and l pick a button and Enter opens it for the selected session (Up and Down on the Mac preset) |
| Enter | Open the selected session's pane, or close it (Cmd+O on the Mac preset) |
| o | Show only the selected session |
| f | Next status filter: All, Running, Needs you, Stopped |
| L | Next layout: Auto, Columns, Rows, Main |
| Z | Zoom the focused pane, or go back to the split |
| Ctrl+H, J, K, L | Move to the pane left, below, above or right, and on to the cards, buttons, sidebar and side panel (also Space w h, j, k, l, and Alt+Cmd+arrows on the Mac preset) |
| <, > | Move the focused pane earlier or later |
| s, r, R | Stop, resume or restart the focused session, after a confirmation (s ends a terminal) |
| i | Insert mode: every key goes to the agent |
| Ctrl+Space | Back to Normal mode |
| Up, Down | Scroll a line (the mouse on the Mac preset) |
| Ctrl+U, Ctrl+D | Scroll half a screen (vim preset) |
| Page Up, Page Down | Scroll a screen |
| g g, G | Scroll to the oldest or the newest line (Home, End on the Mac preset) |
| w | Switch every agent on screen between Attach and Watch, in place; on a session that isn't running, read what it did |
| W | The same for the focused pane alone (also a terminal of yours) |
| / | Search the terminal, scrollback included (Enter next, Shift+Enter previous) |
| q | Detach the focused pane |
| Ctrl+C, Ctrl+V | Copy the selection, paste into the session (Cmd on a Mac; in Insert mode add Shift) |

Click a pane to focus it. Drag to select and the text is copied when you let go; double-click
picks a word and triple-click a line, and both copy too. Right-click a pane for Copy, Paste
(in Insert mode), Select All and Clear Selection; Ctrl+Shift+A (Cmd+A on a Mac) selects
everything, scrollback included, in Normal mode. Ctrl+click (Cmd+click on a Mac) opens a link.

The wheel or trackpad scrolls the pane under the pointer, and what you read stays put while the
agent goes on; "↓ lines" in the pane's footer goes back to the newest. A full-screen program
(vim, htop, a CLI's full-screen view) is scrolled itself. In Insert mode a program that takes
the mouse also gets your clicks and drags; hold Shift to select text instead.

![The terminal's right-click menu](screenshots/terminal-menu.png) You
can also open a session from the palette (Ctrl+P, then its name, like atlas@SHOP-1).

## Watch mode

Watch mode turns a session's pane into a page to read. There is no separate transcript screen: a
running session, a stopped one and one that ended long ago all open the same way, with the same
keys, on Sessions. Press w on Sessions, or w on a task (Dashboard, Tasks or Task detail) to watch
its agents. When several agents run, Tako asks which to watch, as Attach does. Space g w opens
Sessions in Watch mode from anywhere, and Esc goes back to the screen you came from.

![Watch mode](screenshots/watch.png)

Each kind of entry has its own look:

| Entry | Looks like |
| --- | --- |
| Prompt | A card in your accent color, with its turn's number |
| Agent output | Plain text under the agent's name, with headings, lists, tables and code |
| Summary | A green card: the agent's last reply before you prompt it again, or before it stops |
| Thinking | Quiet italics beside a yellow line |
| Tool call | One line: the tool, what it worked on, how long it took and a tick or a cross |
| File edit | The same line with the lines added and removed; Enter shows the diff |
| Command | The same line with the command; Enter shows all of it |
| Tool output | Dimmed text beside a line, under its call |
| Failure | A red card with the reason |
| Message, question | A card in blue or in your attention color |

It opens on prompts, agent outputs and summaries. What you don't see is one quiet line that counts
it, like "2 tool calls, 1 edit, 1 failed"; Enter opens that line in place. A question for you
always shows. Times count from the first entry shown. An agent with several sessions has a tab for
each, with a dot on the current one. Watch mode reads Tako's own copy of the transcript, so
finished sessions stay readable after their worktrees are gone.

### Choosing what shows

f opens a list of the kinds with how many of each there are:

![The filter list](screenshots/watch-filter.png)

| Key | Does |
| --- | --- |
| j, k | Move (0 and $, or g g and G, go to the ends) |
| Space | Tick or untick the kind |
| *, d | All or none, or back to the default three |
| Enter | Show what is ticked; the page stays where you were reading |
| Esc | Close the list and change nothing |

### Keys

These act on the pane that has the keys. Everything takes a click too.

| Key | Does |
| --- | --- |
| j, k | Scroll the page; the mark on the left follows and shows which entry the other keys act on (k and the mouse wheel pause following) |
| Ctrl+U, Ctrl+D, Page Up, Page Down | Scroll half a page or a page |
| g g, 0 | The first entry (Home on the Mac preset) |
| G, $ | The newest entry (End on the Mac preset) |
| Enter, z | Show or hide the entry's full text, or what a quiet line folds |
| f | Choose the kinds that show |
| m | Switch between the default kinds and everything |
| e, E | The next failure, or only the failures |
| / | Search the transcript (Enter keeps it, Esc clears it) |
| F | Follow new entries live, or pause |
| g t, g T | The agent's next or previous session (Ctrl+Tab on the Mac preset) |
| g f | Open the entry's file |
| y | Copy the entry |
| n | Write an answer to the question at the bottom of the page |
| w | Back to the terminal |
| Esc | Back to where you were |

Watch mode shows the newest 1,000 entries that match; search or filter to reach older ones.

## Activity

Activity is the story of what agents, Tako and you did, newest first. Every entry is one plain
sentence with an icon for its kind and a colour for how it went: green for done, red for failed,
yellow for interrupted, blue for running, and your attention colour for what waits on you. The
colours come from your theme. It opens on the current project and updates as things happen.

![Activity](screenshots/activity.png)

- **Cards** count what needs you, failed, was interrupted, is running and is done. Click one to
  show only those entries; click it again for all.
- **Kinds** (tasks, workflow, tool calls, messages, checks and more) and the Project, Task and
  Agent lists narrow the page. In a narrow window the kinds become a list too.
- **Tool calls** show what an agent is doing now: how many files it read and edited and which
  commands it ran, gathered into one entry.
- **Details** open under an entry: the whole message, a check's output, the steps of a tool call
  or the session and event behind it. Copy details copies them.
- **Minimal** hides everyday entries, such as tool calls and settings, and keeps the rest.

The cards and the search cover the newest 1,000 events that match your other filters.

| Key | Does |
| --- | --- |
| j, k | Move through the entries |
| 0, $ | First or last entry |
| Enter | Open what the entry is about: the task, the session or the request |
| z | Show or hide the entry's details |
| f, s | Next kind, next status (each ends back at all) |
| p, t, g | Next project, task, agent (each ends back at all) |
| m | Everything or Minimal |
| / | Search (Enter keeps it, Esc clears it) |
| y | Copy the entry's details |
| Esc | Clear the filters |

## Usage

Usage shows what agents used and did over a date range: tokens, working time, estimated cost and
stage runs. The four cards sum the range and compare it with the same length of time before it;
the card you choose is what the chart, the rankings and the breakdown measure. The page updates as
agents work, and its colours follow your theme.

![Usage: tokens, in Tako Dark](screenshots/usage.png)

![Usage: working time, in Tako Light](screenshots/usage-time.png)

- The chart splits the range into hours or days in your local calendar. The line across a bar is
  the period before. Point at a bar for its numbers, or at a model or agent to see its part.
- Working time is running, waiting for you (an approval) and idle, from session status changes. A
  session's time counts for the model it used most.
- What the cost pays for splits the cost into input, cache writes, cache reads and output.
- Worth knowing picks out what stands out, such as the model that costs most and how long agents
  waited for you.
- Breakdown groups the range by task, agent, model, project, workspace or CLI. History lists the
  stage runs: when, which agent and model, how long, tokens, cost and result.

| Key | Does |
| --- | --- |
| 1, 2, 3, 4 | Tokens, Working time, Estimated cost, Stage runs |
| r, R | Next or previous range: Today, 1h, 12h, 24h, 1w, 1m, Custom (two dates) |
| p, w, g, m | Filter by project, workspace, agent or model |
| v | Breakdown or History |
| b | Next grouping: task, agent, model, project, workspace, CLI |
| j, k | Move through the rows |
| Enter | Breakdown: show only that row. History: open the run's task |
| Esc | Clear the filters |
| c | Model prices |
| e | Export the list as CSV to Downloads (tako-usage.csv or tako-stage-runs.csv) |

Clicking does the same; a double click opens a row. Work with no task (such as the planner's)
shows as Project work.

Tokens and models come from each agent CLI's transcript. "Not reported" is a session whose CLI
gives no tokens; "Not recorded" is tokens stored without a model, such as those from before Tako
saved it. They count as tokens but have no cost.

Costs are estimates, not a bill: a subscription plan is charged differently. Tako comes with prices
for common models, in US dollars per 1M tokens. Model prices (c) lists the models you used; type
over a price to use your own, or clear a row to go back to the built-in one. A model with no price
is left out of the cost, and the page names it.

## Projects

Projects is where a project and its git repos are set up. The list on the left shows each
project with its key and workspace count, and a dot when something needs you, is blocked, runs or
waits in the queue; the right side shows the chosen project: how many of its tasks run at once, a
Status card (its tasks by state, how many are completed and how many agents are running), its workspaces
(one git checkout each; More settings has the name, merge, deploy and workflow settings) and the
agents it tries first for each role, with who leads and who writes its tasks. Its Sources tab holds
where its tasks come from, and its Delivery tab what happens after a merge. A project needs at least one workspace before its first
task, and a banner says so until it has one.

![Projects](screenshots/projects.png)

| Key | Does |
| --- | --- |
| j, k | Pick a project (on Sources and Delivery: a row; there [ and ] pick the project) |
| t | Next tab: Overview, Sources, Delivery |
| n | Add a project (name, key prefix like SHOP, description) |
| w | Add a workspace (see below): the repo's path, its name and short code, the branch tasks start from, the verify command and what agents should know about it |
| e | Edit the name and description (the key prefix never changes) |
| +, - | More or fewer tasks at once |
| [, ] then v | Pick a workspace card, then edit its verify command |
| r then 1 to 9 | Pick the lead, a role or a writer row, then set the lead or add or remove that agent (agents are tried in the order shown) |
| x | Archive the project (asks first: Enter confirms, Esc cancels), or un-archive it |

The button at the top right of a workspace card archives that workspace: new tasks can't pick it, and
its folder and branches stay on disk. Tako refuses while a task that isn't done or archived still
uses it. With archived items shown (Space .), the same button brings it back.

On Sources, n adds a source, e edits the chosen one, p previews what it would import and x archives
it (asks first). On Delivery, Enter edits a row or flips a switch.

In a form, Tab moves between fields, Enter saves and Esc closes. Ctrl+V pastes into a field,
Ctrl+C copies it and Ctrl+X cuts it (Cmd on a Mac); this works in every form in Tako, and
Option or AltGr characters type as usual. For the workspace path, Browse… (Ctrl+O, Cmd+O on a
Mac) opens the system folder picker, or type or paste the path: quotes, a trailing slash, a
file:// link or a folder inside the repo are all fine, Tako finds the repo's top (a `~` is
your home folder); the branch, when given, must exist in it, else the repo's
own default is used. Clicking a chip, a card or a button does the same as its key.

## Agents

Agents is the global roster: every project uses these agents. The list on the left shows each
agent's avatar, its title and
CLI, how many sessions it has live, and Off when it is disabled. The right side shows the chosen
agent on one page, in five sections: Profile (name, title, role, colour and rank), Model and CLI
(the CLI, model, extra arguments and live sessions at once), Rules (the Markdown it gets at
launch), Permissions (whether it may message you on its own) and Work (its live sessions and
finished ones, newest first), with the launch command Tako runs under them. A new agent is made
on the same page. Six agents are built
in: Lead, Writer, Analyst, Developer, Tester and Reviewer. Your own go first for the same role, so
a new reviewer made here is the one Tako sends reviews to.

Each built-in agent has its own character (the Analyst's is the one with the planner's notepad).
Your own agents start in their role's outfit, placeholder art until the final characters land.
Click an agent's avatar (or press p) to give it another: the built-in agents' six, twenty more
(Fox, Panda, Wizard, Ghost and others), the ones that dress for the role, or a picture of your
own. Upload image takes a PNG, JPEG or WebP, or drop one on the popup; Tako keeps the middle
square in the `avatars` folder next to its database. Backups hold the database alone, so copy that
folder too when you move to another computer. An
agent has a model, and an Economy and a Performance one for tasks on those
[profiles](workflows.md#three-graphs-one-per-profile); left empty, it uses its model for all three. An
agent's colour can be one of the named ones or any other: Custom on Profile, or `C`, opens a
chart of colours and a field for a hex like `#FFB01F`. The avatar tries each colour on as you
pick, and Enter saves it.

![Agents](screenshots/agents.png)

| Key | Does |
| --- | --- |
| j, k | Pick an agent |
| 1 to 5 | Go to a section |
| p | Choose or upload an avatar |
| n | Add an agent |
| e | Edit the name, title, model, extra arguments and rules, from the section you are in |
| r, R | Next or previous role |
| h, l | Previous or next avatar |
| c | Next colour |
| C | Pick any colour |
| i | Next CLI |
| [, ] | Fewer or more live sessions at once |
| -, + | Lower or raise the rank (lower is more senior) |
| d | Disable (asks first) or enable: a disabled agent gets no new work |
| x | Archive the agent (asks first), or un-archive it |
| b | Reset a built-in agent to how Tako ships it (asks first) |
| space | On Permissions, let the agent message you or stop it |

In a form, Tab moves between fields, Alt+1 to Alt+5 go to a section and Alt+P opens the avatars,
← and → pick a role or CLI, Enter saves (Shift+Enter is a new line in the rules) and Esc cancels,
asking first when something you put in would be lost.
While a form is open every change waits for Save, so Cancel undoes them all; with none open, a
click or key saves at once. The
code name comes from the name when left empty and never changes. Clicking a role, a swatch,
a chip, a switch or a button does the same as its key.

## Settings

Settings (Ctrl+, or Cmd+, on a Mac) has ten sections on the left, under two headings. Everyday:
General, Automation, Sessions, Keybindings, Themes, and Data and daemon. Advanced: Task types,
Workflows, Prompt templates and Agent CLIs. A project's sources and delivery are in Projects. Every change goes to `takod` straight
away and applies at once: takod reads a setting each time it uses it, so there is nothing to save or restart.

![Settings: Automation](screenshots/settings.png)

General sets the text, the window and how Tako starts, beside a sample that shows the fonts
and size in use. Text has the interface font, the size (11 to 16 points) and the code font: Enter
on a font opens a list you can type in to search, with each name drawn in its own font. Window
has the glass effect as four pictures (Auto, Off, Sidebar, Whole window) and its opacity. Startup
and notifications has Open Tako at login (the daemon keeps running either way) and the Needs you
count. A setting that differs from its default is tagged Changed: r puts the focused one back,
and Shift+R puts them all back after you confirm.

![Settings: General](screenshots/settings-general.png)

Themes picks the theme, or light and dark themes that follow
the system, and the accent colour. Automation holds the merge switch (merge without your approval) and
the limits, each with its range: tasks running at once per project and workflow stages running
at once. Below them is the profile new tasks run on (Economy, Balanced or Performance), which picks
each workflow's graph and each agent's model. Switch the scope between Global and the current project with g; each row says whether
its value is set globally or for this project. Raising tasks running at once starts a waiting
task straight away.

![Settings: prompt templates by moment](screenshots/settings-templates.png)

Prompt templates is laid out by moment: when Tako sends a template. The moments run down the
left under their headings: Launch (a new session), Recap (one that picks up again) and Agent
Collaboration (how agents ask and answer each other, in every stage's prompt). Each row names the
template in use, with a dot when that one is an edited built-in or one of yours. `j` and `k` move
between moments and `f` finds one by name. In a narrow window the list folds into a picker with
arrows.

A moment's templates are tabs over the body; `h` and `l` move between them. Each tab says whether
the template is in use, built-in or yours, and edited. The actions sit right under the tabs: Use
for this moment (`u`), Edit (`e`), Duplicate (`d`), Reset (`r`, once a built-in was edited; asks first),
Archive (`x`) and New (`n`). Using a template sets `template.<kind>`, and the next agent launch
sends it.

The body shows each variable in its group's colour. Beside it, the preview is the text the agent
reads, with the sample values underlined, and the variables panel lists the ones the body uses
with their sample values and the rest by group. `/` finds a variable; a click (or Enter in the
find box) copies it, or types it at the caret while you edit.

In the edit form the preview follows as you type. Type `{{` in the body to list the variables
that fit; keep typing to narrow the list and press Tab to complete the first. A mistyped
variable is marked in red and can't be saved: Tako names the one you most likely meant, and
`⌥⏎` writes it. The templates of a workflow's edges complete placeholders the same way.

![Settings: Agent CLIs](screenshots/settings-clis.png)

Agent CLIs lists the coding agents Tako can drive. The right side shows the chosen CLI's launch
and resume commands, how it finds the resume token, and the patterns Tako reads from its
terminal (idle, permission prompt, cleared conversation), with where its transcript lives and
its format. Edit, duplicate and add CLIs in a form; built-ins can be reset. Test launch (t) runs
the launch command's program with `--version`, without a shell, and shows what it answered or
that it isn't on your PATH.

Sessions holds how interrupted sessions resume and when a session counts as failed. Terminals use
the code font from General and keep 10,000 lines per session.

![Settings: Keybindings](screenshots/settings-keybindings.png)

Keybindings lists every action with the keys that run it: its name, its command underneath, and
all its key sets on one row. The places on the left (Everywhere, Dashboard, Needs you, Task list,
Task, Inbox, Sessions, Watch, Activity, Usage, Projects, Agents, Settings and Workflow editor) choose
where; h and l step through them, and a dot marks a place with
changed or conflicting keys. Inside a place the actions sit under what they are for. / finds an
action by name, command or key; ? then any key shows everything that key runs and where; f steps
through All, Changed, Off and Conflicts. p switches between the Vim and Mac standard presets.

On the focused action, Enter records new keys: press them, and a second key within a second makes
a sequence such as g t; Esc cancels. n adds a second set of keys instead of replacing the first.
If the keys already run another action in the same place, Tako says which and offers to use them
here and turn the other off (Enter), try other keys (Backspace) or cancel. Space turns an action
off or on, r puts it back to the keys Tako ships, and Reset these (Shift+R) does that for every
action listed; both ask first. Moving in a list, the digits, Enter and Esc are fixed.

![Settings: Themes, in Tako Light](screenshots/settings-themes.png)

Themes opens on a large preview of the theme in use: a small Tako window in its colours. Below
it every theme sits under its family (Tako, Tokyo Night, Catppuccin and so on). Move onto a theme
with h j k l or the pointer and the large preview shows it without changing the app; Enter or a
click uses it, and Esc goes back to the one in use. / finds a theme by name and f steps through
All, Dark and Light.

Appearance picks Light, Dark or Follow system (s). Light and Dark stop following the system and,
if the theme in use is the other kind, switch to the theme kept for that mode. While following
the system, two slots show the theme for light mode and the one for dark mode; click a slot to
see the themes that fit it, then pick one. Accent chooses the accent colour (a steps to the
next): Auto takes the system's accent, else the theme's own.

![Settings: Data and daemon](screenshots/settings-data.png)

Data and daemon opens on five tiles: the daemon, live sessions, the event readers, the last
backup and the database. A tile turns orange when something wants attention: a reader with
events still to handle, or no backup in the last week. The page asks takod again every few
seconds while it is open; r asks now.

The Daemon card shows the version, how long takod has been running, its process, socket and
database (Copy puts a path on the clipboard) and the last five starts, each with how long the
run lasted and whether it stopped cleanly or crashed. Restart daemon (Shift+T) restarts takod
after asking: running agents and terminals stop with it, and the agents' sessions resume once it is
back. Event readers lists the background jobs
that react to events, each Caught up or a number of events behind.

Back up now (b) writes a copy of the whole database to the backups folder next to it. Each
backup has its own Restore and Delete; j and k move between them, Enter restores the focused
one and x deletes it, each after you confirm. Restoring keeps a copy of what it replaces, and
takod refuses while sessions are running. Export settings (e) writes `tako.toml` next to the
database, the same file `tako config export` makes.

What Tako stores lists every table by area (Work, Agents and sessions, Messages, Projects,
Settings, Daemon) with its row count; empty tables fold into one line. / finds a table by
name.

| Key | Does |
| --- | --- |
| 1 to 9 | Pick one of the first nine sections |
| [, ] | The section before or after |
| j, k | Move between rows or templates |
| space | Flip a switch, or move a theme on |
| -, + | Lower or raise a number, inside its range |
| g | On Automation, switch between Global and the current project |
| n | New item: a task type, role, stage type, template, CLI or set of keys |
| e or Enter | Edit the chosen item |
| d | Duplicate it (on Workflows, D copies it for the current project) |
| r | Put it back to what Tako ships (asks first); on General, the focused setting |
| x | Archive it (asks first), or un-archive it |
| u | Make the chosen template active for its kind |
| t, v, o, / | On Agent CLIs: test launch the chosen CLI, show its patterns or transcript settings, find one |
| Enter, n, Space, r, Shift+R | On Keybindings: change keys, add a set, turn an action off or on, reset it, reset all listed |
| h l, /, ?, f, p | On Keybindings: change place, find, look up a key, filter, switch preset |
| Enter, Esc, s, c | On Themes: use the theme, stop previewing, follow the system, next accent |
| h j k l, /, f | On Themes: move between themes, find one, show all, dark or light |
| b, Enter, x, e | On Data and daemon: back up, restore or delete the focused backup, export settings |
| Shift+T, i, / | On Data and daemon: restart takod (asks first), ask it again, find a table |

In a form, Tab moves between fields, ← and → pick an option, Shift+Enter starts a new line in a
long field, Enter saves and Esc closes. Check lists are comma separated; empty CLI
fields are left out.

### Workflows

![Workflow editor](screenshots/settings-workflows.png)

Workflows lists the built-in workflows (read only), your own, and below them the roles and stage
types a workflow may name. What it all means is in
[Workflows](workflows.md#three-graphs-one-per-profile). Enter opens a workflow in the editor: the
three profiles as tabs, the graph, and under it what you can add and the settings of what you
selected.

On the list, `n` makes a new role or stage type, `d` copies the selected row (`D` copies a workflow
for the current project), Enter opens a workflow or edits a role or type of yours, and `x` archives
it after asking.

| Key | In the editor |
| --- | --- |
| h j k l, arrows | Move through stages, groups and edges |
| Enter, Tab | Go to the settings of what is selected; Esc goes back |
| n | Add a stage after it |
| e | Start an edge; move to where it ends and press Enter |
| Space, then g | Mark stages, then group them |
| G | Split the group |
| x | Delete it (Tako asks first) |
| Alt+← Alt+→ | Move a stage or group earlier or later |
| [ ] | The profile before or after |
| = | Make this profile the same as Balanced (asks first when it has its own graph), or give it its own graph |
| t | Dry run of the graph on show |
| Ctrl+Enter | Publish (Cmd+Enter on a Mac) |
| d, D | Duplicate the workflow, for everything or for this project |
| X | Drop the draft (Tako asks first) |

In the settings, j and k or Tab pick a field, h and l change it, and Enter types into it: Enter
saves, Shift+Enter starts a new line and Esc drops the text. In a template, `{{` lists the
placeholders and Tab completes one, `p` shows it as the agent reads it and `r` brings Tako's own text
back.

Every change is kept as a draft. Publishing makes it the next version, which new runs use; tasks
already running keep the version they started on. If something would stop it from running, Tako says
what and goes there. The letters can be changed in Keybindings, under Workflow editor; moving,
Enter, Tab and Esc are fixed.

## On your desktop

Tako fits in with the rest of your system:

- **Needs you count:** the app icon shows how many items wait for you (the Dock badge on macOS,
  the launcher count on Linux docks that support it). Right-click the icon for Needs You and
  New Task…; on Windows they are in the taskbar jump list. Turn the count off with Show the
  Needs you count in Settings, General.
- **Notifications:** when takod flags a new approval (the project's notify_on types) and Tako
  isn't in front, you get a system notification. Click it to open the item in Needs you.
- **Open at login:** the setting in Settings, General adds Tako as a login item (a LaunchAgent
  on macOS, the Run key on Windows, an autostart entry on Linux).
- **Links:** `tako://task/SHOP-12` opens that task, `tako://needs` opens Needs you and
  `tako://new` starts a new task. Paste one in a browser, a chat or a terminal
  (`open` on macOS, `xdg-open` on Linux, `start` on Windows). If Tako is already running, the
  link goes to that window.
- **Accent colour:** Auto follows your system's accent (macOS, Windows and GNOME), or pick one
  of Tako's own in Settings, Themes.
- **Glass effect:** lets the blurred desktop show through Tako. In Settings, General, pick
  sidebar, window (every screen, terminals and the status bar too) or off; auto uses the sidebar
  where the system is known to blur (macOS, Windows, and Hyprland or KDE on Wayland). Glass
  opacity goes from 40 to 100 percent; lower lets more through. Changes show at once. From the
  command line: `tako config set ui.glass window` and `tako config set ui.glass_opacity 65`.
  On Linux the compositor does the blur (on Hyprland, `decoration:blur`); without it the
  desktop shows through sharp.

Tako registers its links and login item only for a normal install; with `TAKO_HOME` set (test
and development runs) it leaves your system alone.

## Command palette

![Command palette](screenshots/palette.png)

Ctrl+P (Cmd+K or Cmd+P on a Mac) finds any screen, task, session, agent or command by name and shows
its shortcut. Enter on a task opens its page and on an agent shows it in Agents; the commands are the
ones that do something on the screen you are on. Keys follow the vim preset by default; a Mac preset is included too.
