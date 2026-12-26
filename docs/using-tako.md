# Using Tako

Every screen and its main keys. New here? Start with [Getting started](getting-started.md).

These are the main keys of the Vim preset, the default. On a Mac, press Cmd instead of Ctrl, except with G,
U, D, H, J, K, L and Space. **Settings › Keybindings** lists every key, changes them and has a Mac preset.
The pictures show made-up sample work.

## Getting around

| Key | Opens |
| --- | --- |
| Ctrl+1 | [Dashboard](#dashboard) |
| Ctrl+2 | [Needs you](#needs-you) |
| Ctrl+3 | [Tasks](#tasks) |
| Ctrl+4 | [Sessions](#sessions) |
| Ctrl+5, Ctrl+6 | [Activity and Usage](#activity-and-usage) |
| Ctrl+7 | [Projects](#projects) |
| Ctrl+8 | [Agents](#agents) |
| Ctrl+, | [Settings](#settings) |
| Ctrl+N | [New task](#new-task), from anywhere |
| Ctrl+P | Command palette: find any screen, task, agent or command |
| Space | The keys that work on this screen |

These work the same everywhere:

| Key | Does |
| --- | --- |
| j k h l | Move |
| 0, $ | First, last |
| Enter, Esc | Open, go back |
| a | Yes, or start |
| x | No, or remove (asks first when work would be lost) |
| n | Something new, or write an answer |
| Ctrl+H J K L | Move between the parts of the window |
| Ctrl+B | Make the sidebar smaller, or hide it |
| Ctrl+G | Write the text field in your own editor (`$EDITOR`) |
| Ctrl+Shift+A | Show or hide archived items |

The mouse does all of it too: click to select, click again to open. Drag over any text to copy it.

## Open a project folder

![The first run](screenshots/first-run.png)

A project starts with a git repo. Tako asks for one on the first run; later, press Space O. `o` chooses
the folder and `p` types its path. Tako picks the rest, and **Change** beside a row picks something else.

## Dashboard

![Dashboard](screenshots/dashboard.png)

What runs now, what needs you, what starts next and what is done. You can answer right here.

| Key | Does |
| --- | --- |
| a c x | Yes, changes or no, as the buttons say |
| 1 to 9 | Pick an answer to a question |
| w | Watch the selected task's agents |

## New task

![New task, in Tako Light](screenshots/new-task-light.png)

Say what should be done and press Ctrl+Enter. The Writer turns it into a full task, and agents start when
there is room. The chips are optional:

| Chip | What it sets |
| --- | --- |
| Project | Where the task goes |
| Asks before merge | [When Tako asks you](configuration.md#when-tako-asks-you), for this task |
| Ask me first | An agent asks you about the goal before the task is written |
| More | Repos, priority, profile and the tasks it waits for. The Writer picks what you leave |

## Tasks

![Tasks board](screenshots/tasks.png)

| Column | What is in it |
| --- | --- |
| Backlog | Not started, or still being written |
| Queued | Starts by itself when there is room, or when the task it waits for is done |
| Running | Agents are at work |
| Needs you | It can't go on without you. The card says why |
| Done | Merged, or finished with nothing to merge |

| Key | Does |
| --- | --- |
| a, b | Start it, or put it back in the backlog |
| J K | Later or earlier in the queue |
| = - | Raise or lower the priority |
| t, w, S | Attach to its agents, watch them, open its terminals |
| v, / | Board or list, filter |
| x | Archive it |

## The task page

Enter opens a task. When it waits for you, a bar at the top says for what, and a, c and x answer it.

| Key | Does |
| --- | --- |
| 1, 2, 3 | Overview, Progress, Changes |
| t, w, S | Attach to its agents, watch them, open its terminals |
| A | When Tako asks you, for this task |
| W | Have the Writer rewrite it, until it starts |
| X | Cancel the task |

**Overview** has the goal, the acceptance criteria and the results of tests and reviews.

![Progress](screenshots/task-detail.png)

**Progress** shows each repo's stages, then the delivery. Select a stage to see what happens in it.

| Key | On Progress |
| --- | --- |
| r | Retry the stage |
| R | Give it to another agent |
| > | Skip an optional stage |
| u | Resume a blocked repo |
| v | Show the stages as a line or a graph |

![Changes](screenshots/task-git.png)

**Changes** has every commit, with the agent that made it. j and k move over the commits, J and K over the
files, and Enter shows the changed lines.

## Needs you

![Needs you, with a merge selected](screenshots/needs-you.png)

Everything that waits for you, in every project, the longest wait first.

| Kind | a | c | x |
| --- | --- | --- | --- |
| Problem: a task is stuck | Try again | Send it back with a note | Cancel the task |
| Question from an agent | Send the answer | | |
| Permission: an agent's tool asks first | Allow once | | Deny |
| Plan | Approve | Ask for changes | |
| Merge | Merge | Ask for changes | Reject |
| Task to review, before it starts | Start | Ask for changes | Reject |
| Stage approval, from your workflow | Approve | Ask for changes | Reject |

| Key | Does |
| --- | --- |
| 1 to 9, n | Pick an answer, or write your own |
| d | On a merge: read the changes |
| g | On a problem: give the work to another agent |
| s | Open the session that asks |
| e, W, b | On a task to review: edit it, have it rewritten, or send it to the backlog |
| v | What you decided before |

**Before a merge asks you,** Tako has tried it on a copy and run your check command there. The card says
how that went. Your branch hasn't moved yet. The check command runs the task's own code on your computer,
before you approve the merge.

If the merge clashes or the check fails, the work goes back to the developer, up to twice, before you get
a Problem.

## Sessions

Each agent works in its own terminal. Open several to see them side by side.

- **Normal** mode: the keys are Tako's.
- **Insert** mode (`i`): every key goes to the agent. **Ctrl+Space** goes back.

| Key | Does |
| --- | --- |
| h l, Enter | Pick a session, then open or close its pane |
| o | Show only this session |
| w | Watch: read the session as a page. Again: back to the terminal |
| t, S | The task's agents, or a shell of your own in its folder |
| L, Z | Next layout, zoom the pane |
| Ctrl+U, Ctrl+D, / | Scroll, search |
| s, r, R | Stop, resume or restart the session |
| q | Close the pane. The agent keeps working |

### Watch mode

Watch mode shows what an agent did as a page, for running and finished sessions. Nothing you press
reaches the agent. It opens on prompts, agent outputs and summaries; the rest is folded into one line that
Enter opens.

| Key | Does |
| --- | --- |
| f | Choose what shows: Space ticks, Enter applies |
| m | The default kinds, or everything |
| g g, G | The first and the newest entry |
| e, E | The next failure, or only failures |
| /, y | Search, copy the entry |
| n | Answer the agent's question |
| F | Follow live, or pause |

## Activity and Usage

![Activity](screenshots/activity.png)

**Activity** is the story of what agents, Tako and you did, newest first. f and s filter by kind and
status, m hides everyday entries and / searches. `t` goes to Usage and back.

![Usage](screenshots/usage.png)

**Usage** shows tokens, working time, estimated cost and stage runs (1 to 4). r changes the dates, b groups
the list by task, agent, model and more, and e saves it as CSV.

Costs are estimates, not a bill. A subscription is charged differently. c shows the model prices, and you
can type your own.

## Projects

![Projects](screenshots/projects.png)

A project's repos, sources and delivery. [Configuration](configuration.md#projects-and-repos) explains
the fields.

| Key | Does |
| --- | --- |
| t | Next tab: Overview, Sources, Delivery |
| n | Open a project folder (on Sources: add a source) |
| w | Add a repo |
| e | Edit the name and, until the first task, the key |
| + - | More or fewer tasks at once |
| r, then 1 to 9 | Pick a role, then the agents this project tries first for it |
| x | Archive it. Your folders and branches stay |

## Agents

![Agents](screenshots/agents.png)

Your team, shared by every project. Lead, Writer, Analyst, Developer, Tester and Reviewer come with Tako.
Your own agents go first for the same role.

| Key | Does |
| --- | --- |
| n, e | Add an agent, edit it |
| 1 to 5 | Its sections: profile, model and CLI, rules, permissions, work |
| p | Pick an avatar, or upload a picture |
| [ ] | Fewer or more sessions at once |
| d | Disable it, so it gets no new work |
| b | Reset a built-in agent |

## Settings

Every change applies at once. `1` to `9` open the first nine sections and `C` opens Agent CLIs.

| Section | What it holds |
| --- | --- |
| General | Fonts, size, glass, open at login |
| Automation | [When Tako asks you](configuration.md#when-tako-asks-you), and limits |
| Sessions | How interrupted sessions resume |
| Keybindings | Every key: find it, change it, or switch to the Mac preset |
| Themes | Light, dark or follow the system, and the accent color |
| Data and daemon | Backups, restore, export, restart, how long history is kept |
| Task types | Which workflow each type of task uses |
| Workflows | [The workflow editor](workflows.md#the-editor) |
| Prompt templates | What Tako sends to agents when a session starts or resumes |
| Agent CLIs | The AI tools Tako can run. `t` tests one |

![Settings: Keybindings](screenshots/settings-keybindings.png)

### Workflows

The page opens on your first workflow with its three profiles under each other; `j` `k` go through the rest.
What it all means is in [Workflows](workflows.md). In a workflow:

| Key | Does |
| --- | --- |
| Enter | Into the workflow, then the details of what is selected; Esc goes back |
| h j k l | Move over stages, groups and arrows, up and down into the next profile too |
| n, e | Add a stage, add a hand-off |
| Space, then g | Mark stages, then group them (G splits a group) |
| x | Delete it |
| u, Ctrl+R | Undo, redo (Ctrl+Z and Ctrl+Shift+Z too) |
| Ctrl+Enter | Save, for you only |
| Ctrl+Shift+Enter | Publish to new tasks, saving first |
| p | The exact text a stage gets |
| [ ] | The profile before or after |
| = | Make this profile the same as Balanced, or give it its own graph |
| t | Dry run |
| d, D | Copy the workflow, for everything or for this project |
| X | Drop the changes since the published version |

## On your desktop

- **Notifications:** Tako tells you when something needs you or a task is done. The app icon shows how
  many items wait.
- **Links:** `tako://task/SHOP-12` opens a task, `tako://needs` opens Needs you and `tako://new` starts a
  new task.
- **In the background:** close the window and the agents keep working. The daemon, `takod`, runs them. To
  stop it, and them, run `tako daemon stop`.
