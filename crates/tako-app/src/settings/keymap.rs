//! Settings → Keybindings: every action with the keys that run it, by place and by purpose.
//! One row per action (a command with its arguments in one context), however many key sets
//! it has. Find by name, command or key, or press a key to see what it runs; record new keys
//! for the focused action, add a second set, turn it off or put it back.

use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, Keystroke,
    ParentElement as _, Rgba, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::Value;
use tako_proto::setup::{DisableParams, IdParams, PresetParams, RebindParams};

use super::model::{self, KEY_CONTEXTS, KeyRow};
use super::panes::stroke;
use super::templates::{FIND_MAX, FindLook, card, tag};
use crate::agents::OnClick;
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::{hsla, wash};
use crate::connection::SetupCall;
use crate::keys::bindings::LEADER;
use crate::keys::registry;
use crate::new_task::chips;
use crate::theme::Theme;

/// The keybinding presets, as the seed names them.
const PRESETS: [&str; 2] = ["vim", "mac"];
/// How long a recording waits for the next key of a sequence.
pub(crate) const SEQUENCE_WAIT: Duration = Duration::from_millis(1000);
/// The longest sequence a recording takes.
const MAX_STROKES: usize = 3;
/// Below this width the places are chips over the list, not a column beside it.
const NARROW: f32 = 700.0;

/// What an action is for: the headings inside a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Purpose {
    /// Getting from one thing to the next.
    Moving,
    /// Search, filters and sorting.
    Finding,
    /// How the screen is laid out and what it shows.
    View,
    /// Work on a task.
    Tasks,
    /// Answering an approval.
    Approvals,
    /// Running and talking to agents.
    Sessions,
    /// Typing into a terminal.
    Terminal,
    /// Changing a workflow's graph in the editor.
    Workflows,
    /// Changing projects, agents and settings.
    Setup,
    /// Files, editors and the clipboard.
    Files,
    /// The app itself, its windows and the daemon.
    App,
    /// Anything else.
    Other,
}

impl Purpose {
    /// The purpose of `command`.
    #[must_use]
    pub(crate) fn of(command: &str) -> Self {
        let (area, verb) = command.split_once('.').unwrap_or((command, ""));
        match (area, verb) {
            ("nav" | "project" | "start", _)
            | ("settings", "open")
            | ("list", "next" | "prev" | "first" | "last")
            | ("pane", "focus")
            | ("board", "column_next" | "column_prev")
            | ("session", "next" | "prev")
            | ("watch", "next_tab" | "prev_tab")
            | ("workflow", "profile")
            | ("projects", "next_tab" | "agents")
            | ("task", "tab" | "needs" | "attempt" | "run" | "stage")
            | ("terminal", "scroll") => Self::Moving,
            ("list" | "filter" | "palette" | "leader", _)
            | ("archive", "toggle")
            | ("session", "filter" | "only")
            | ("terminal", "search")
            | ("watch", "search" | "next_failed" | "only_failed" | "pick_kinds")
            | ("activity", "kind" | "status" | "project" | "task" | "agent" | "search" | "clear")
            | (
                "usage",
                "range" | "range_back" | "project" | "workspace" | "agent" | "model" | "clear",
            )
            | ("settings", "find" | "filter" | "lookup")
            | ("task" | "approval", "filter") => Self::Finding,
            ("layout" | "pane" | "sidebar" | "inspector" | "theme" | "keys", _)
            | ("board", "toggle_view")
            | ("watch", "toggle_view" | "toggle_fold" | "follow_live")
            | ("workflow", "preview_template" | "dry_run")
            | ("dashboard", "measure")
            | ("activity", "details" | "minimal" | "next_tab")
            | ("usage", "measure" | "list" | "group" | "next_tab")
            | ("settings", "accent" | "follow_system" | "patterns" | "transcript")
            | ("task", "source" | "view" | "turn" | "fit" | "zoom_in" | "zoom_out" | "brief") => {
                Self::View
            }
            ("activity" | "task", "copy" | "copy_branch") | ("usage", "export") => Self::Files,
            ("task", _) | ("board", "start" | "backlog") => Self::Tasks,
            ("approval", _) => Self::Approvals,
            ("session", _) | ("watch", "answer") => Self::Sessions,
            ("terminal", _) => Self::Terminal,
            ("workflow", _) => Self::Workflows,
            ("field" | "worktree", _) | ("watch", "copy_entry" | "open_file") => Self::Files,
            ("app" | "window" | "daemon", _) | ("settings", "backup" | "refresh" | "restart") => {
                Self::App
            }
            ("projects" | "agents" | "settings" | "usage", _) => Self::Setup,
            _ => Self::Other,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Moving => "Moving",
            Self::Finding => "Finding and filtering",
            Self::View => "Layout and view",
            Self::Tasks => "Tasks",
            Self::Approvals => "Approvals",
            Self::Sessions => "Agents and sessions",
            Self::Terminal => "Terminal",
            Self::Workflows => "Editing the workflow",
            Self::Setup => "Setting things up",
            Self::Files => "Files and copying",
            Self::App => "Tako and its window",
            Self::Other => "Other",
        }
    }

    fn glyph(self) -> Glyph {
        match self {
            Self::Moving => path::UPDOWN,
            Self::Finding => path::FILTER,
            Self::View => path::GRID,
            Self::Tasks => path::TASKS,
            Self::Approvals => path::CHECK,
            Self::Sessions => path::ROBOT,
            Self::Terminal => path::KEYBOARD,
            Self::Workflows => path::BRANCH,
            Self::Setup => path::SETTINGS,
            Self::Files => path::DOC,
            Self::App => path::TAKO,
            Self::Other => path::MORE,
        }
    }
}

/// Which actions the list shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Show {
    /// Every action.
    #[default]
    All,
    /// Those whose keys aren't what Tako ships.
    Changed,
    /// Those with no keys on.
    Off,
    /// Those whose keys also run something else in the same place.
    Conflicts,
}

impl Show {
    const EVERY: [Self; 4] = [Self::All, Self::Changed, Self::Off, Self::Conflicts];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Changed => "Changed",
            Self::Off => "Off",
            Self::Conflicts => "Conflicts",
        }
    }

    fn fits(self, a: &Action) -> bool {
        match self {
            Self::All => true,
            Self::Changed => a.changed(),
            Self::Off => a.off(),
            Self::Conflicts => a.conflict,
        }
    }
}

/// New keys being recorded for a row.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Recording {
    /// The keybinding row they are for.
    pub(crate) row: String,
    /// They join the action's keys instead of replacing the row's.
    pub(crate) add: bool,
    /// The keys pressed so far.
    pub(crate) strokes: Vec<String>,
    /// What already runs on these keys in the same place, once they are known to clash.
    pub(crate) clash: Option<String>,
    /// Counts the keys pressed, so a wait started before the last one ends nothing.
    turn: u64,
}

/// One action in one place, with every key set it has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Action {
    /// Where it applies.
    pub(crate) context: String,
    /// The command.
    pub(crate) command: String,
    /// The command's arguments as stored.
    pub(crate) args: Option<String>,
    /// What it does, in plain words.
    pub(crate) label: String,
    /// What it is for.
    pub(crate) purpose: Purpose,
    /// Its rows: those that are on first, yours before Tako's.
    pub(crate) rows: Vec<KeyRow>,
    /// Its keys also run another action in the same place.
    pub(crate) conflict: bool,
}

impl Action {
    /// The rows that are on.
    fn live(&self) -> impl Iterator<Item = &KeyRow> {
        self.rows.iter().filter(|r| !r.disabled)
    }

    /// No keys run it.
    pub(crate) fn off(&self) -> bool {
        self.live().next().is_none()
    }

    /// Its keys aren't what Tako ships.
    pub(crate) fn changed(&self) -> bool {
        self.rows.iter().any(|r| !r.builtin)
    }

    /// The rows the list shows: those that are on, else what would come back on.
    pub(crate) fn shown(&self) -> Vec<&KeyRow> {
        let live: Vec<&KeyRow> = self.live().collect();
        if !live.is_empty() {
            return live;
        }
        let mine: Vec<&KeyRow> = self.rows.iter().filter(|r| !r.builtin).collect();
        if mine.is_empty() {
            self.rows.iter().collect()
        } else {
            mine
        }
    }

    /// The keys Tako ships that yours replaced.
    pub(crate) fn was(&self) -> Vec<&str> {
        if !self.changed() {
            return Vec::new();
        }
        self.rows
            .iter()
            .filter(|r| r.builtin && r.disabled)
            .map(|r| r.keys.as_str())
            .collect()
    }

    /// The command with its arguments, as stored.
    fn command_label(&self) -> String {
        self.rows
            .first()
            .map_or_else(|| self.command.clone(), KeyRow::command_label)
    }

    fn same(&self, other: &Self) -> bool {
        self.context == other.context && self.command == other.command && self.args == other.args
    }
}

/// Whether one key set is the other, or starts it: both can't work in one place.
fn overlap(a: &str, b: &str) -> bool {
    let (a, b): (Vec<&str>, Vec<&str>) = (
        a.split_whitespace().collect(),
        b.split_whitespace().collect(),
    );
    let n = a.len().min(b.len());
    n > 0 && a[..n] == b[..n]
}

/// Every action the rows make, by place, then purpose, then name.
#[must_use]
pub(crate) fn actions(rows: Vec<KeyRow>) -> Vec<Action> {
    let mut out: Vec<Action> = Vec::new();
    for r in rows {
        if let Some(a) = out
            .iter_mut()
            .find(|a| a.context == r.context && a.command == r.command && a.args == r.args)
        {
            a.rows.push(r);
            continue;
        }
        let args = r
            .args
            .as_deref()
            .and_then(|a| serde_json::from_str::<Value>(a).ok());
        let label = registry::find_in(&r.command, args.as_ref(), &r.context)
            .map_or_else(|| r.command_label(), |c| c.title.to_owned());
        out.push(Action {
            context: r.context.clone(),
            command: r.command.clone(),
            args: r.args.clone(),
            label,
            purpose: Purpose::of(&r.command),
            rows: vec![r],
            conflict: false,
        });
    }
    for a in &mut out {
        a.rows.sort_by(|x, y| {
            (x.disabled, x.builtin, &x.keys).cmp(&(y.disabled, y.builtin, &y.keys))
        });
    }
    let clash: Vec<bool> = out
        .iter()
        .map(|a| {
            a.live()
                .any(|r| !clashing(&out, &a.context, &r.keys, a).is_empty())
        })
        .collect();
    for (a, c) in out.iter_mut().zip(clash) {
        a.conflict = c;
    }
    out.sort_by(|a, b| {
        place_rank(&a.context)
            .cmp(&place_rank(&b.context))
            .then_with(|| a.purpose.cmp(&b.purpose))
            .then_with(|| a.label.cmp(&b.label))
    });
    out
}

/// The actions in `context`, other than `own`, that `keys` would clash with.
fn clashing<'a>(all: &'a [Action], context: &str, keys: &str, own: &Action) -> Vec<&'a Action> {
    all.iter()
        .filter(|a| a.context == context && !a.same(own))
        .filter(|a| a.live().any(|r| overlap(&r.keys, keys)))
        .collect()
}

fn place_rank(c: &str) -> (usize, &str) {
    let at = KEY_CONTEXTS
        .iter()
        .position(|x| *x == c)
        .unwrap_or(KEY_CONTEXTS.len());
    (at, c)
}

/// A place's name, as the list shows it.
pub(crate) fn place_label(ctx: &str) -> String {
    match ctx {
        "global" => "Everywhere".into(),
        // As the screens are named.
        "approval" => "Needs you".into(),
        "terminal" => "Sessions".into(),
        "start" => "Opening a folder".into(),
        "task_list" => "Task list".into(),
        "workflow" => "Workflow editor".into(),
        other => {
            let mut s = other.replace('_', " ");
            if let Some(f) = s.get(..1) {
                let up = f.to_uppercase();
                s.replace_range(..1, &up);
            }
            s
        }
    }
}

fn plural(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

impl TakoApp {
    /// Every action, whatever the list shows.
    pub(crate) fn keymap_actions(&self) -> Vec<Action> {
        actions(
            self.store
                .setup
                .as_deref()
                .map(model::key_rows)
                .unwrap_or_default(),
        )
    }

    /// The key a look-up is about, once one was pressed.
    fn keymap_looked_up(&self) -> Option<&str> {
        self.settings_ui
            .key_lookup
            .as_deref()
            .filter(|k| !k.is_empty())
    }

    /// The actions on show: the key looked up decides alone; else the place, the state
    /// filter and the find box together.
    pub(crate) fn keymap_shown(&self) -> Vec<Action> {
        let all = self.keymap_actions();
        if let Some(key) = self.keymap_looked_up() {
            let leader = self.keymap.leader.as_str();
            let first = |keys: &str| {
                let k = keys.split_whitespace().next().unwrap_or_default();
                k == key || (k == LEADER && key == leader)
            };
            return all
                .into_iter()
                .filter(|a| a.live().any(|r| first(&r.keys)))
                .collect();
        }
        let ui = &self.settings_ui;
        let query = ui.key_find.query();
        all.into_iter()
            .filter(|a| ui.key_context.as_deref().is_none_or(|c| a.context == c))
            .filter(|a| ui.key_show.fits(a))
            .filter(|a| {
                query.is_empty()
                    || a.label.to_lowercase().contains(&query)
                    || a.command_label().to_lowercase().contains(&query)
                    || a.rows.iter().any(|r| {
                        r.keys.to_lowercase().contains(&query)
                            || self.keymap.show(&r.keys).to_lowercase().contains(&query)
                    })
            })
            .collect()
    }

    /// How many actions are on show.
    pub(super) fn keymap_len(&self) -> usize {
        self.keymap_shown().len()
    }

    fn keymap_focused(&self) -> Option<Action> {
        let mut shown = self.keymap_shown();
        let at = self.settings_ui.row.min(shown.len().saturating_sub(1));
        (at < shown.len()).then(|| shown.swap_remove(at))
    }

    /// Whether the page is taking every key: for new keys, a look-up, or its find box.
    pub(crate) fn keymap_capturing(&self) -> bool {
        let ui = &self.settings_ui;
        ui.recording.is_some() || ui.key_lookup.is_some() || ui.key_find.on
    }

    /// The preset takod's rows hold.
    fn key_preset(&self) -> String {
        self.store
            .setup
            .as_deref()
            .and_then(|s| model::global(s, "keys.preset"))
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| "vim".to_owned())
    }

    fn keymap_set_preset(&mut self, preset: &str, cx: &mut Context<Self>) {
        self.projects_send(
            SetupCall::KeyPreset(PresetParams {
                preset: preset.to_owned(),
            }),
            cx,
        );
    }

    fn keymap_pick_place(&mut self, place: Option<&str>) {
        self.settings_ui.key_context = place.map(str::to_owned);
        self.settings_ui.row = 0;
        self.settings_ui.reveal.follow(0);
    }

    /// The next or previous place: all of them, then each in order.
    fn keymap_step_place(&mut self, by: isize) {
        let n = KEY_CONTEXTS.len() + 1;
        let at = match self.settings_ui.key_context.as_deref() {
            None => 0,
            Some(c) => KEY_CONTEXTS
                .iter()
                .position(|x| *x == c)
                .map_or(0, |i| i + 1),
        };
        let next = (at + n).saturating_add_signed(by) % n;
        self.keymap_pick_place(
            next.checked_sub(1)
                .and_then(|i| KEY_CONTEXTS.get(i))
                .copied(),
        );
    }

    pub(super) fn keymap_step_show(&mut self) {
        let at = Show::EVERY
            .iter()
            .position(|s| *s == self.settings_ui.key_show)
            .unwrap_or(0);
        self.settings_ui.key_show = Show::EVERY[(at + 1) % Show::EVERY.len()];
        self.settings_ui.row = 0;
    }

    /// Starts recording keys for the focused action: new ones, or a set more.
    pub(super) fn keymap_record(&mut self, add: bool, cx: &mut Context<Self>) {
        let Some(a) = self.keymap_focused() else {
            return;
        };
        let Some(row) = a.shown().first().map(|r| r.id.clone()) else {
            return;
        };
        if add && a.off() {
            self.toast("It is off: change its keys, or turn it on first".into(), cx);
            return;
        }
        self.settings_ui.key_lookup = None;
        self.settings_ui.recording = Some(Recording {
            row,
            add,
            ..Recording::default()
        });
    }

    /// Turns the focused action off, or back on.
    fn keymap_toggle(&mut self, cx: &mut Context<Self>) {
        let Some(a) = self.keymap_focused() else {
            return;
        };
        let off = a.off();
        let ids: Vec<String> = if off {
            a.shown().iter().map(|r| r.id.clone()).collect()
        } else {
            a.live().map(|r| r.id.clone()).collect()
        };
        for id in ids {
            self.projects_send(
                SetupCall::DisableKey(DisableParams { id, disabled: !off }),
                cx,
            );
        }
    }

    /// What puts `a` back to what Tako ships: your rows go, and a built-in that was only
    /// turned off comes back on.
    fn keymap_reset_calls(a: &Action) -> Vec<SetupCall> {
        let mine: Vec<SetupCall> = a
            .rows
            .iter()
            .filter(|r| !r.builtin)
            .map(|r| SetupCall::ResetKey(IdParams { id: r.id.clone() }))
            .collect();
        if !mine.is_empty() {
            return mine;
        }
        a.rows
            .iter()
            .filter(|r| r.disabled)
            .map(|r| {
                SetupCall::DisableKey(DisableParams {
                    id: r.id.clone(),
                    disabled: false,
                })
            })
            .collect()
    }

    /// Asks before putting the focused action back to what Tako ships.
    pub(super) fn keymap_reset(&mut self, cx: &mut Context<Self>) {
        let calls = self
            .keymap_focused()
            .map(|a| Self::keymap_reset_calls(&a))
            .unwrap_or_default();
        let Some(a) = self.keymap_focused().filter(|_| !calls.is_empty()) else {
            self.toast("These are already the keys Tako ships".into(), cx);
            return;
        };
        self.ask(
            crate::confirm::Confirm {
                title: format!("Reset the keys of {}?", a.label).into(),
                body: "It goes back to the keys Tako ships. Keys you chose for it are removed."
                    .into(),
                label: "Reset keys".into(),
                danger: true,
                action: crate::confirm::ConfirmAction::Setups(calls),
            },
            cx,
        );
    }

    /// Asks before putting every action on show back to what Tako ships.
    pub(super) fn keymap_reset_all(&mut self, cx: &mut Context<Self>) {
        let calls: Vec<SetupCall> = self
            .keymap_shown()
            .iter()
            .flat_map(Self::keymap_reset_calls)
            .collect();
        if calls.is_empty() {
            return;
        }
        let place = self
            .settings_ui
            .key_context
            .as_deref()
            .map_or_else(|| "every place".to_owned(), place_label);
        self.ask(
            crate::confirm::Confirm {
                title: format!("Reset the keys in {place}?").into(),
                body: "Every action listed goes back to the keys Tako ships. Keys you chose \
                       for them are removed."
                    .into(),
                label: "Reset keys".into(),
                danger: true,
                action: crate::confirm::ConfirmAction::Setups(calls),
            },
            cx,
        );
    }

    /// A key on the page while nothing captures; true when it was used.
    pub(super) fn keymap_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        match key {
            "enter" => self.keymap_record(false, cx),
            "space" | " " => self.keymap_toggle(cx),
            "h" | "left" => self.keymap_step_place(-1),
            "l" | "right" => self.keymap_step_place(1),
            _ => return false,
        }
        true
    }

    /// Switches between the Mac and Vim keys.
    pub(super) fn keymap_next_preset(&mut self, cx: &mut Context<Self>) {
        let next = PRESETS[usize::from(self.key_preset() != "mac")];
        self.keymap_set_preset(next, cx);
    }

    pub(super) fn keymap_find(&mut self) {
        let ui = &mut self.settings_ui;
        ui.key_lookup = None;
        ui.key_find.on = true;
        ui.key_find
            .caret
            .place(&ui.key_find.text, ui.key_find.text.len(), false);
    }

    pub(super) fn keymap_lookup(&mut self) {
        self.settings_ui.key_find.on = false;
        self.settings_ui.key_lookup = Some(String::new());
        self.settings_ui.row = 0;
    }

    /// Leaves a look-up for the place of the action at `at` in it, with that action focused.
    fn keymap_go_to(&mut self, at: usize) {
        let Some(a) = self.keymap_shown().into_iter().nth(at) else {
            return;
        };
        let ui = &mut self.settings_ui;
        ui.key_lookup = None;
        ui.key_find.clear();
        ui.key_show = Show::All;
        ui.key_context = Some(a.context.clone());
        self.settings_ui.row = self
            .keymap_shown()
            .iter()
            .position(|x| x.same(&a))
            .unwrap_or(0);
        self.settings_ui.reveal.follow(0);
    }

    /// A key while the page captures them all: new keys, a look-up, or the find box.
    pub(crate) fn settings_record(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let used = if self.settings_ui.recording.is_some() {
            self.keymap_record_key(ks, cx)
        } else if self.settings_ui.key_lookup.is_some() {
            self.keymap_lookup_key(ks)
        } else if self.settings_ui.key_find.on {
            self.keymap_find_key(ks, cx)
        } else {
            return false;
        };
        cx.notify();
        used
    }

    fn keymap_lookup_key(&mut self, ks: &Keystroke) -> bool {
        if ks.key == "escape" && !ks.modifiers.modified() {
            self.settings_ui.key_lookup = None;
            self.settings_ui.row = 0;
        } else if let Some(key) = stroke(ks) {
            self.settings_ui.key_lookup = Some(key);
            self.settings_ui.row = 0;
        }
        true
    }

    fn keymap_find_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let find = &mut self.settings_ui.key_find;
        let m = ks.modifiers;
        if find.caret.key(&mut find.text, ks, false).is_some() {
            // An editing key: the caret did it.
        } else if crate::keys::clip_key(ks) == Some(crate::keys::Clip::Paste) {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                let text = crate::keys::paste_text(&text, false);
                find.caret.insert(&mut find.text, &text, Some(FIND_MAX));
            }
        } else {
            match ks.key.as_str() {
                "escape" => find.clear(),
                "enter" | "tab" | "down" => find.on = false,
                "space" => find.caret.insert(&mut find.text, " ", Some(FIND_MAX)),
                k => match crate::keys::typed(ks) {
                    Some(c) => find.caret.insert(&mut find.text, c, Some(FIND_MAX)),
                    // Quit and close-window go on to their bindings; other shortcuts wait.
                    None if m.platform || m.control || m.alt => return matches!(k, "q" | "w"),
                    None => {}
                },
            }
        }
        self.settings_ui.row = 0;
        true
    }

    fn keymap_record_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let plain = !ks.modifiers.modified();
        if ks.key == "escape" && plain {
            self.settings_ui.recording = None;
            return true;
        }
        let Some(rec) = self.settings_ui.recording.as_mut() else {
            return false;
        };
        if rec.clash.is_some() {
            // The keys are taken: Enter takes them over, Backspace starts again.
            match ks.key.as_str() {
                "enter" if plain => self.keymap_commit(true, cx),
                "backspace" if plain => {
                    rec.strokes.clear();
                    rec.clash = None;
                    rec.turn += 1;
                }
                _ => {}
            }
            return true;
        }
        let Some(key) = stroke(ks) else {
            return true;
        };
        rec.strokes.push(key);
        rec.turn += 1;
        if rec.strokes.len() >= MAX_STROKES {
            self.keymap_commit(false, cx);
            return true;
        }
        let turn = rec.turn;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEQUENCE_WAIT).await;
            let _gone = this.update(cx, |app, cx| {
                let waiting = app
                    .settings_ui
                    .recording
                    .as_ref()
                    .is_some_and(|r| r.turn == turn && r.clash.is_none());
                if waiting {
                    app.keymap_commit(false, cx);
                    cx.notify();
                }
            });
        })
        .detach();
        true
    }

    /// Sends the recorded keys, unless they clash and `take_over` wasn't chosen yet.
    fn keymap_commit(&mut self, take_over: bool, cx: &mut Context<Self>) {
        let Some(rec) = self.settings_ui.recording.clone() else {
            return;
        };
        let keys = rec.strokes.join(" ");
        let all = self.keymap_actions();
        let own = all.iter().find(|a| a.rows.iter().any(|r| r.id == rec.row));
        let Some(own) = own.filter(|_| !keys.is_empty()) else {
            self.settings_ui.recording = None;
            return;
        };
        if own.live().any(|r| r.keys == keys) {
            self.settings_ui.recording = None;
            self.toast(format!("{} already runs it", self.keymap.show(&keys)), cx);
            return;
        }
        let taken = clashing(&all, &own.context, &keys, own);
        if !take_over && let Some(first) = taken.first() {
            let more = taken.len() - 1;
            let label = if more == 0 {
                first.label.clone()
            } else {
                format!("{} and {more} more", first.label)
            };
            if let Some(r) = self.settings_ui.recording.as_mut() {
                r.clash = Some(label);
            }
            return;
        }
        self.settings_ui.recording = None;
        self.projects_send(
            SetupCall::Rebind(RebindParams {
                id: rec.row,
                keys,
                add: rec.add,
                take_over,
            }),
            cx,
        );
    }

    /// One key set as keycaps, a cap for each key of a sequence.
    fn keycaps(&self, t: &Arc<Theme>, keys: &str, dim: bool) -> gpui::Div {
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(3.0))
            .when(dim, |d| d.opacity(0.5))
            .children(
                keys.split_whitespace()
                    .map(|k| Kbd::new(t, self.keymap.show(k))),
            )
    }

    /// Keybindings: find, look up and filter, the places, and each action with its keys.
    pub(super) fn settings_keymap_view(&self, t: &Arc<Theme>) -> AnyElement {
        let c = &t.c;
        let ui = &self.settings_ui;
        let all = self.keymap_actions();
        let shown = self.keymap_shown();
        let wide = ui.room >= NARROW;
        let looking = ui.key_lookup.is_some();
        let focus = ui.row.min(shown.len().saturating_sub(1));

        let weak = ui.weak.clone();
        let presets = crate::components::segmented::Segmented::new(
            t,
            "settings-preset",
            ["Vim".to_owned(), "Mac standard".to_owned()],
            usize::from(self.key_preset() == "mac"),
        )
        .on_select(move |i, _, cx| {
            if let Some(this) = &weak {
                let _gone = this.update(cx, |app, cx| {
                    app.keymap_set_preset(PRESETS[i.min(1)], cx);
                    cx.notify();
                });
            }
        });
        let find = self.find_box(
            t,
            &ui.key_find,
            &FindLook {
                id: "settings-key-find",
                hint: "Find an action, a command or a key",
                keycap: "settings.find@settings",
                place: |app, at, extend| {
                    let find = &mut app.settings_ui.key_find;
                    find.caret.place(&find.text, at, extend);
                },
            },
            self.settings_click(|app, _| app.keymap_find()),
        );
        let lookup = div()
            .id("settings-key-lookup")
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(7.0))
            .h(px(30.0))
            .px(px(10.0))
            .rounded(px(t.radii.input))
            .border_1()
            .border_color(hsla(if looking { c.accent_ring } else { c.line2 }))
            .bg(if looking {
                wash(c.accent, 0.14)
            } else {
                hsla(c.raised)
            })
            .text_size(px(12.5))
            .text_color(hsla(c.fg))
            .hover(|s| s.bg(hsla(c.hover)))
            .cursor_pointer()
            .on_click(self.settings_click(|app, _| {
                if app.settings_ui.key_lookup.is_some() {
                    app.settings_ui.key_lookup = None;
                } else {
                    app.keymap_lookup();
                }
            }))
            .child(Icon::new(path::KEYBOARD, c.fg2).size(13.0))
            .child("Find by pressing a key")
            .child(Kbd::new(t, self.keys_of("settings.lookup@settings")));
        let top = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(find.flex_1().min_w(px(220.0)))
            .child(lookup)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .gap(px(7.0))
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg2))
                    .child(presets)
                    .child(Kbd::new(t, self.keys_of("settings.preset@settings")))
                    .child(div().pl(px(6.0)).child("Leader"))
                    .child(Kbd::new(t, self.keymap.show(LEADER))),
            );

        let in_place: Vec<&Action> = all
            .iter()
            .filter(|a| ui.key_context.as_deref().is_none_or(|p| a.context == p))
            .collect();
        let count = |s: Show| in_place.iter().filter(|a| s.fits(a)).count();
        let shows = chips(
            t,
            Show::EVERY.into_iter().map(|s| {
                let pick = self.settings_click(move |app, _| {
                    app.settings_ui.key_show = s;
                    app.settings_ui.row = 0;
                });
                let label: SharedString = format!("{} {}", s.label(), count(s)).into();
                (label, ui.key_show == s, false, pick)
            }),
        );
        let filters = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(shows)
            .child(Kbd::new(t, self.keys_of("settings.filter@settings")));

        let list = if looking {
            self.keymap_lookup_card(t, &shown, focus)
        } else {
            self.keymap_list_card(t, &shown, focus, wide)
        };
        let places = (!looking).then(|| self.keymap_places(t, &all, wide));
        let body = if wide {
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(14.0))
                .children(places)
                .child(div().flex_1().min_w_0().child(list))
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .children(places)
                .child(list)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(top)
            .when(!looking, |d| d.child(filters))
            .child(body)
            .child(
                div()
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(c.fg3))
                    .child("Tako keys inside a terminal start with ⌃Space."),
            )
            .into_any_element()
    }

    /// The places: a column beside the list, or chips over it in a narrow window.
    fn keymap_places(&self, t: &Arc<Theme>, all: &[Action], wide: bool) -> AnyElement {
        let c = &t.c;
        let chosen = self.settings_ui.key_context.as_deref();
        let mut items: Vec<(Option<&'static str>, String, usize, bool, bool)> = vec![(
            None,
            "All".to_owned(),
            all.len(),
            all.iter().any(Action::changed),
            all.iter().any(|a| a.conflict),
        )];
        for ctx in KEY_CONTEXTS {
            let here = || all.iter().filter(|a| a.context == ctx);
            items.push((
                Some(ctx),
                place_label(ctx),
                here().count(),
                here().any(Action::changed),
                here().any(|a| a.conflict),
            ));
        }
        if !wide {
            return chips(
                t,
                items.into_iter().map(|(ctx, name, n, _, _)| {
                    let pick = self.settings_click(move |app, _| app.keymap_pick_place(ctx));
                    let label: SharedString = format!("{name} {n}").into();
                    (label, chosen == ctx, false, pick)
                }),
            );
        }
        let mut rail = card(t)
            .flex_none()
            .w(px(196.0))
            .p(px(8.0))
            .gap(px(1.0))
            .child(
                div()
                    .px(px(9.0))
                    .pt(px(4.0))
                    .pb(px(6.0))
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg3))
                    .child("WHERE"),
            );
        for (i, (ctx, name, n, changed, conflict)) in items.into_iter().enumerate() {
            let on = chosen == ctx;
            let dot = |color: Rgba| div().size(px(6.0)).rounded_full().bg(hsla(color));
            rail = rail.child(
                div()
                    .id(("settings-key-place", i))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(7.0))
                    .h(px(32.0))
                    .px(px(9.0))
                    .rounded(px(t.radii.control))
                    .border_1()
                    .border_color(hsla(if on { c.accent_ring } else { c.raised }))
                    .when(on, |d| d.bg(hsla(c.accent_soft)))
                    .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                    .text_color(hsla(if on { c.fg } else { c.fg2 }))
                    .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .cursor_pointer()
                    .on_click(self.settings_click(move |app, _| app.keymap_pick_place(ctx)))
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .when(conflict, |d| d.child(dot(c.red)))
                    .when(changed && !conflict, |d| d.child(dot(c.orange)))
                    .child(
                        div()
                            .font(t.fonts.mono.clone())
                            .text_size(px(10.5))
                            .text_color(hsla(c.fg3))
                            .child(n.to_string()),
                    ),
            );
        }
        let legend = |color: Rgba, text: &'static str| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(div().size(px(6.0)).rounded_full().bg(hsla(color)))
                .child(text)
        };
        rail.child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(10.0))
                .mt(px(6.0))
                .px(px(9.0))
                .pt(px(8.0))
                .pb(px(2.0))
                .border_t_1()
                .border_color(hsla(c.line))
                .text_size(px(11.0))
                .text_color(hsla(c.fg3))
                .child(legend(c.orange, "changed"))
                .child(legend(c.red, "conflict")),
        )
        .into_any_element()
    }

    /// The chosen place's actions under their headings.
    fn keymap_list_card(
        &self,
        t: &Arc<Theme>,
        shown: &[Action],
        focus: usize,
        wide: bool,
    ) -> AnyElement {
        let c = &t.c;
        let ui = &self.settings_ui;
        let place = ui.key_context.as_deref();
        let changed = shown.iter().filter(|a| a.changed()).count();
        let off = shown.iter().filter(|a| a.off()).count();
        let mut note = plural(shown.len(), "action");
        if changed > 0 {
            note.push_str(&format!(" · {changed} changed"));
        }
        if off > 0 {
            note.push_str(&format!(" · {off} off"));
        }
        let hint = |keys: [&'static str; 2], what: &'static str| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(Kbd::new(t, keys[0]))
                .child(Kbd::new(t, keys[1]))
                .child(what)
        };
        let head = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(10.0))
            .min_h(px(42.0))
            .px(px(14.0))
            .py(px(6.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child(place.map_or_else(|| "All".to_owned(), place_label)),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg2))
                    .child(note),
            )
            .when(changed > 0 || off > 0, |d| {
                d.child(
                    div()
                        .id("settings-key-reset-all")
                        .text_size(px(12.0))
                        .text_color(hsla(c.accent_fg))
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .on_click(self.settings_click(|app, cx| app.keymap_reset_all(cx)))
                        .child("Reset these"),
                )
            })
            .child(div().flex_1())
            .when(wide, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .text_size(px(11.5))
                        .text_color(hsla(c.fg3))
                        .child(hint(["j", "k"], "action"))
                        .child(hint(["h", "l"], "where")),
                )
            });
        let mut list = card(t).overflow_hidden().child(head);
        // Under All the headings are the places; inside a place, what the actions are for.
        let mut heading: Option<(String, Glyph)> = None;
        for (i, a) in shown.iter().enumerate() {
            let next = match place {
                None => (place_label(&a.context), path::KEYBOARD),
                Some(_) => (a.purpose.label().to_owned(), a.purpose.glyph()),
            };
            if heading.as_ref().map(|h| &h.0) != Some(&next.0) {
                let n = shown
                    .iter()
                    .filter(|x| match place {
                        None => x.context == a.context,
                        Some(_) => x.purpose == a.purpose,
                    })
                    .count();
                list = list.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(7.0))
                        .px(px(14.0))
                        .pt(px(12.0))
                        .pb(px(6.0))
                        .border_t_1()
                        .border_color(hsla(c.line))
                        .child(Icon::new(next.1, c.fg3).size(12.0))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(hsla(c.fg2))
                                .child(next.0.to_uppercase()),
                        )
                        .child(
                            div()
                                .font(t.fonts.mono.clone())
                                .text_size(px(10.5))
                                .text_color(hsla(c.fg3))
                                .child(n.to_string()),
                        ),
                );
                heading = Some(next);
            }
            list = list.child(self.keymap_row(t, a, i, i == focus, None));
        }
        if shown.is_empty() {
            list = list.child(
                div()
                    .px(px(14.0))
                    .py(px(18.0))
                    .border_t_1()
                    .border_color(hsla(c.line))
                    .text_color(hsla(c.fg2))
                    .child(if ui.key_find.query().is_empty() {
                        "No actions here match the filter."
                    } else {
                        "Nothing found. Try fewer letters, or look in All."
                    }),
            );
        }
        list.into_any_element()
    }

    /// What the key looked up runs, place by place.
    fn keymap_lookup_card(&self, t: &Arc<Theme>, shown: &[Action], focus: usize) -> AnyElement {
        let c = &t.c;
        let key = self.keymap_looked_up();
        let title = match key {
            None => "Press a key to see what it runs".to_owned(),
            Some(_) if shown.is_empty() => "runs nothing".to_owned(),
            Some(_) => format!("runs {}", plural(shown.len(), "action")),
        };
        let done = div()
            .id("settings-key-lookup-done")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .h(px(28.0))
            .px(px(9.0))
            .rounded(px(t.radii.input))
            .border_1()
            .border_color(hsla(c.line2))
            .text_size(px(12.0))
            .hover(|s| s.bg(hsla(c.hover)))
            .cursor_pointer()
            .on_click(self.settings_click(|app, _| app.settings_ui.key_lookup = None))
            .child("Done")
            .child(Kbd::new(t, "esc"));
        let head = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .min_h(px(46.0))
            .px(px(14.0))
            .py(px(6.0))
            .children(key.map(|k| self.keycaps(t, k, false)))
            .child(
                div()
                    .flex_1()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child(title),
            )
            .child(done);
        let mut list = card(t).overflow_hidden().child(head);
        for (i, a) in shown.iter().enumerate() {
            list = list.child(self.keymap_row(t, a, i, i == focus, Some(place_label(&a.context))));
        }
        list.child(
            div()
                .px(px(14.0))
                .py(px(10.0))
                .border_t_1()
                .border_color(hsla(c.line))
                .text_size(px(12.0))
                .text_color(hsla(c.fg2))
                .child("Press another key to look it up, or click an action to go to it."),
        )
        .into_any_element()
    }

    /// One action: its name and command, its keys and state, and under the focused one what
    /// you can do with it. With `place` it is a look-up's row, and a click goes to it.
    fn keymap_row(
        &self,
        t: &Arc<Theme>,
        a: &Action,
        i: usize,
        focused: bool,
        place: Option<String>,
    ) -> AnyElement {
        let c = &t.c;
        let looking = place.is_some();
        let rec = self
            .settings_ui
            .recording
            .as_ref()
            .filter(|r| a.rows.iter().any(|row| row.id == r.row));
        let off = a.off();
        let mut keys = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(6.0));
        for (n, r) in a.shown().into_iter().enumerate() {
            if n > 0 {
                keys = keys.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(hsla(c.fg3))
                        .child("or"),
                );
            }
            keys = keys.child(self.keycaps(t, &r.keys, off));
        }
        let was = a.was();
        let state = div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .when(rec.is_some(), |d| {
                d.child(tag(t, "Recording", c.accent_fg, true))
            })
            .when(a.conflict, |d| d.child(tag(t, "Conflict", c.red, true)))
            .when(off, |d| d.child(tag(t, "Off", c.gray, false)))
            .when(!off && a.changed() && rec.is_none(), |d| {
                d.child(tag(t, "Changed", c.orange, true))
            })
            .when(!was.is_empty() && rec.is_none(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .text_size(px(11.0))
                        .text_color(hsla(c.fg3))
                        .child("was")
                        .children(was.iter().map(|k| self.keycaps(t, k, true))),
                )
            });
        let main = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .children(place.map(|p| {
                div()
                    .flex_none()
                    .w(px(84.0))
                    .text_size(px(11.5))
                    .text_color(hsla(c.fg2))
                    .child(p)
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .when(off, |d| d.opacity(0.6))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(c.fg))
                            .child(a.label.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .font(t.fonts.mono.clone())
                            .text_size(px(11.0))
                            .text_color(hsla(c.fg3))
                            .child(a.command_label()),
                    ),
            )
            .child(state)
            .child(keys);
        let pick = if looking {
            self.settings_click(move |app, _| app.keymap_go_to(i))
        } else {
            self.settings_click(move |app, _| app.settings_ui.row = i)
        };
        let under = match rec {
            Some(r) => Some(self.keymap_recording(t, r)),
            None if focused && !looking => Some(self.keymap_row_actions(t, a, i)),
            None => None,
        };
        div()
            .id(("settings-key", i))
            .flex()
            .flex_col()
            .gap(px(7.0))
            .px(px(14.0))
            .py(px(7.0))
            .min_h(px(44.0))
            .justify_center()
            .border_t_1()
            .border_color(hsla(c.line))
            .when(focused, |d| d.bg(hsla(c.accent_soft)))
            .when(!focused, |d| d.hover(|s| s.bg(hsla(c.hover))))
            .cursor_pointer()
            .on_click(pick)
            .children(self.settings_ui.reveal.mark(focused))
            .child(main)
            .children(under)
            .into_any_element()
    }

    /// What the focused action offers, each with its key.
    fn keymap_row_actions(&self, t: &Arc<Theme>, a: &Action, i: usize) -> AnyElement {
        let c = &t.c;
        let button =
            |id: &'static str, glyph: Glyph, label: &'static str, key: String, on: OnClick| {
                div()
                    .id((id, i))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(28.0))
                    .px(px(9.0))
                    .rounded(px(t.radii.input))
                    .bg(hsla(c.raised))
                    .border_1()
                    .border_color(hsla(c.line2))
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg))
                    .hover(|s| s.bg(hsla(c.hover)))
                    .cursor_pointer()
                    .on_click(on)
                    .child(Icon::new(glyph, c.fg2).size(12.0))
                    .child(label)
                    .child(Kbd::new(t, key))
            };
        let at = move |f: fn(&mut Self, &mut Context<Self>)| {
            self.settings_click(move |app, cx| {
                app.settings_ui.row = i;
                f(app, cx);
            })
        };
        let off = a.off();
        let reset = !Self::keymap_reset_calls(a).is_empty();
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(6.0))
            .child(button(
                "settings-key-change",
                path::EDIT,
                "Change",
                "⏎".into(),
                at(|app, cx| app.keymap_record(false, cx)),
            ))
            .when(!off, |d| {
                d.child(button(
                    "settings-key-add",
                    path::PLUS,
                    "Add a key",
                    self.keys_of("settings.new@settings"),
                    at(|app, cx| app.keymap_record(true, cx)),
                ))
            })
            .child(button(
                "settings-key-toggle",
                if off { path::CHECK } else { path::CLOSE },
                if off { "Turn on" } else { "Turn off" },
                "␣".into(),
                at(Self::keymap_toggle),
            ))
            .when(reset, |d| {
                d.child(button(
                    "settings-key-reset",
                    path::UNDO,
                    "Reset",
                    self.keys_of("settings.reset@settings"),
                    at(Self::keymap_reset),
                ))
            })
            .into_any_element()
    }

    /// The keys pressed so far for a recording, and what to do when they are taken.
    fn keymap_recording(&self, t: &Arc<Theme>, rec: &Recording) -> AnyElement {
        let c = &t.c;
        let caret = div().w(px(1.5)).h(px(15.0)).bg(hsla(c.accent_fg));
        let caps = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .h(px(32.0))
            .px(px(10.0))
            .rounded(px(t.radii.input))
            .border_1()
            .border_color(hsla(c.accent_ring))
            .bg(wash(c.accent, 0.08))
            .children(rec.strokes.iter().map(|k| Kbd::new(t, self.keymap.show(k))))
            .when(rec.clash.is_none(), |d| d.child(caret));
        let first = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child(if rec.add {
                        "Press the keys to add"
                    } else {
                        "Press the new keys"
                    }),
            )
            .child(caps)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg2))
                    .child("A second key within a second makes a sequence.")
                    .child(Kbd::new(t, "esc"))
                    .child("cancels"),
            );
        let button =
            |id: &'static str, label: &'static str, key: &'static str, main: bool, on: OnClick| {
                div()
                    .id(id)
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(28.0))
                    .px(px(10.0))
                    .rounded(px(t.radii.input))
                    .border_1()
                    .border_color(hsla(if main { c.accent } else { c.line2 }))
                    .bg(hsla(if main { c.accent } else { c.raised }))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(if main { c.content } else { c.fg }))
                    .cursor_pointer()
                    .on_click(on)
                    .child(label)
                    .child(div().text_size(px(11.0)).opacity(0.8).child(key))
            };
        let clash = rec.clash.as_ref().map(|what| {
            let keys = self.keymap.show(&rec.strokes.join(" "));
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(8.0))
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(t.radii.input))
                        .bg(wash(c.red, 0.1))
                        .border_1()
                        .border_color(wash(c.red, 0.4))
                        .text_size(px(12.5))
                        .text_color(hsla(c.fg))
                        .child(Icon::new(path::ALERT, c.red).size(14.0))
                        .child(div().flex_1().min_w_0().child(format!(
                            "{keys} already runs {what} here. Two actions can't share keys in \
                             the same place."
                        ))),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(button(
                            "settings-key-take",
                            "Use it here, turn the other off",
                            "⏎",
                            true,
                            self.settings_click(|app, cx| app.keymap_commit(true, cx)),
                        ))
                        .child(button(
                            "settings-key-retry",
                            "Try other keys",
                            "⌫",
                            false,
                            self.settings_click(|app, _| {
                                if let Some(r) = app.settings_ui.recording.as_mut() {
                                    r.strokes.clear();
                                    r.clash = None;
                                    r.turn += 1;
                                }
                            }),
                        ))
                        .child(button(
                            "settings-key-cancel",
                            "Cancel",
                            "esc",
                            false,
                            self.settings_click(|app, _| app.settings_ui.recording = None),
                        )),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(11.0))
            .rounded(px(t.radii.control))
            .border_1()
            .border_color(hsla(c.accent_ring))
            .bg(hsla(c.content))
            .child(first)
            .children(clash)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, context: &str, keys: &str, command: &str, builtin: bool, off: bool) -> KeyRow {
        KeyRow {
            id: id.into(),
            context: context.into(),
            keys: keys.into(),
            command: command.into(),
            args: None,
            builtin,
            disabled: off,
        }
    }

    #[test]
    fn rows_become_one_action_per_command_with_their_state() {
        let all = actions(vec![
            row("b1", "watch", "e", "watch.next_failed", true, true),
            row("u1", "watch", "n", "watch.next_failed", false, false),
            row("b2", "watch", "m", "watch.toggle_view", true, false),
            row("b3", "watch", "x", "watch.toggle_view", true, false),
            row("b4", "watch", "F", "watch.follow_live", true, true),
            row("b5", "global", "g t", "task.new", true, false),
            row("u2", "global", "g", "palette.open", false, false),
        ]);
        let by = |command: &str| all.iter().find(|a| a.command == command).unwrap();
        assert_eq!(all.len(), 5);
        assert_eq!(all[0].context, "global", "places keep their order");

        let next = by("watch.next_failed");
        assert!(next.changed() && !next.off());
        assert_eq!(next.was(), ["e"]);
        assert_eq!(next.shown()[0].id, "u1");

        let view = by("watch.toggle_view");
        assert_eq!(view.shown().len(), 2, "both key sets on one row");
        assert!(!view.changed() && !view.conflict);

        let follow = by("watch.follow_live");
        assert!(follow.off() && !follow.changed());
        assert_eq!(
            follow.shown()[0].keys,
            "F",
            "an off action still shows its keys"
        );

        // `g` starts `g t`: both are in conflict.
        assert!(by("task.new").conflict && by("palette.open").conflict);
    }

    #[test]
    fn every_command_tako_has_a_purpose() {
        let none: Vec<&str> = registry::COMMANDS
            .iter()
            .map(|c| c.command)
            .filter(|c| Purpose::of(c) == Purpose::Other)
            .collect();
        assert!(none.is_empty(), "{none:?}");
        assert_eq!(Purpose::of("watch.next_failed"), Purpose::Finding);
        assert_eq!(Purpose::of("list.next"), Purpose::Moving);
        assert_eq!(Purpose::of("list.sort"), Purpose::Finding);
        assert_eq!(Purpose::of("made.up"), Purpose::Other);
    }

    #[test]
    fn overlapping_keys_are_the_same_or_a_prefix() {
        assert!(overlap("g t", "g"));
        assert!(overlap("g", "g t"));
        assert!(overlap("cmd-k", "cmd-k"));
        assert!(!overlap("g t", "g g"));
        assert!(!overlap("", "g"));
    }
}
