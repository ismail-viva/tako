//! The New task overlay's form, free of GPUI: what you picked, which field has the keys, and
//! the `task.create` parameters it validates into (the same call `tako task new` makes).

use tako_proto::setup::TaskCreateParams;

use crate::autonomy::{LEVELS, Level};
use crate::store::{Pick, ProjectInfo};

/// The longest goal accepted, in characters.
pub(crate) const GOAL_MAX: usize = 10_000;

/// `task.create`'s modes: the Writer completes your words, or the Analyst asks about them first.
const MODES: [&str; 2] = ["rewrite", "goal"];

/// A field of the form, in Tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field {
    /// The task, in your words.
    Goal,
    /// Which project (only with more than one).
    Project,
    /// When Tako asks you about it.
    Autonomy,
    /// The Analyst asks about it before it is written.
    Ask,
    /// Which workspaces, or let the Writer choose.
    Workspaces,
    /// P0 to P4.
    Priority,
    /// Task keys it waits for.
    DependsOn,
    /// The profile it runs on, or the project's.
    Profile,
}

impl Field {
    /// Every field in Tab order.
    pub(crate) const ALL: [Self; 8] = [
        Self::Goal,
        Self::Project,
        Self::Autonomy,
        Self::Ask,
        Self::Workspaces,
        Self::Priority,
        Self::DependsOn,
        Self::Profile,
    ];

    /// The fields under More, which are fine left alone.
    pub(crate) const MORE: [Self; 4] = [
        Self::Workspaces,
        Self::Priority,
        Self::DependsOn,
        Self::Profile,
    ];

    /// Its label.
    #[must_use]
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Goal => "Task",
            Self::Project => "Project",
            Self::Autonomy => "When Tako asks you",
            Self::Ask => "Ask me first",
            Self::Workspaces => "Workspaces",
            Self::Priority => "Priority",
            Self::DependsOn => "Waits for",
            Self::Profile => "Profile",
        }
    }

    /// Whether typed text goes into it.
    #[must_use]
    pub(crate) const fn takes_text(self) -> bool {
        matches!(self, Self::Goal | Self::DependsOn)
    }

    /// Whether it is under More.
    #[must_use]
    pub(crate) fn is_more(self) -> bool {
        Self::MORE.contains(&self)
    }
}

/// The profiles a task can run on: the stored code and its name.
pub(crate) const PROFILES: [(&str, &str); 3] = [
    ("economy", "Economy"),
    ("balanced", "Balanced"),
    ("performance", "Performance"),
];

/// A field that failed validation, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Invalid {
    /// The field to fix.
    pub(crate) field: Field,
    /// What's wrong, as the form shows it.
    pub(crate) message: String,
}

/// The form while the overlay is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NewTaskForm {
    /// The projects it can make a task in.
    pub(crate) projects: Vec<ProjectInfo>,
    /// The chosen project's index.
    pub(crate) project: usize,
    /// The goal, as typed.
    pub(crate) goal: String,
    /// When Tako asks about it (a level's code); none is the project's.
    pub(crate) autonomy: Option<&'static str>,
    /// The Analyst asks about it before it is written.
    pub(crate) ask: bool,
    /// Chosen workspace codes; empty lets the Writer choose.
    pub(crate) workspaces: Vec<String>,
    /// The highlighted workspace chip: 0 is "Let the Writer choose", then each workspace.
    pub(crate) ws_cursor: usize,
    /// 0 (highest) to 4; none lets the writer choose.
    pub(crate) priority: Option<u8>,
    /// The profile it runs on (see [`PROFILES`]); none uses the project's.
    pub(crate) profile: Option<&'static str>,
    /// Task keys, as typed (comma or space between them).
    pub(crate) depends_on: String,
    /// The field with the keys.
    pub(crate) focus: Field,
    /// The caret and selection in the focused text field.
    pub(crate) caret: crate::textedit::Caret,
    /// Sent to takod; waiting for its answer.
    pub(crate) submitting: bool,
    /// What's wrong, after a failed validation or a refusal from takod.
    pub(crate) error: Option<Invalid>,
}

impl NewTaskForm {
    /// A blank form for `projects`, on the one at `current` (the first when out of range).
    #[must_use]
    pub(crate) fn new(projects: Vec<ProjectInfo>, current: Option<&str>) -> Self {
        let project = current
            .and_then(|id| projects.iter().position(|p| p.id == id))
            .unwrap_or(0);
        Self {
            projects,
            project,
            goal: String::new(),
            autonomy: None,
            ask: false,
            workspaces: Vec::new(),
            ws_cursor: 0,
            priority: None,
            profile: None,
            depends_on: String::new(),
            focus: Field::Goal,
            caret: crate::textedit::Caret::default(),
            submitting: false,
            error: None,
        }
    }

    /// The chosen project.
    #[must_use]
    pub(crate) fn project(&self) -> Option<&ProjectInfo> {
        self.projects.get(self.project)
    }

    /// The fields on show, in Tab order (Project only with more than one).
    #[must_use]
    pub(crate) fn fields(&self) -> Vec<Field> {
        Field::ALL
            .into_iter()
            .filter(|f| *f != Field::Project || self.projects.len() > 1)
            .collect()
    }

    /// Moves the keys to the next field (`back`: the previous one), wrapping.
    pub(crate) fn tab(&mut self, back: bool) {
        let fields = self.fields();
        let at = fields.iter().position(|f| *f == self.focus).unwrap_or(0);
        let n = fields.len();
        let next = if back { (at + n - 1) % n } else { (at + 1) % n };
        self.focus = fields[next];
        self.caret.reset();
    }

    /// The focused text field, and the most characters it holds.
    fn text_mut(&mut self) -> Option<(&mut String, Option<usize>)> {
        match self.focus {
            Field::Goal => Some((&mut self.goal, Some(GOAL_MAX))),
            Field::DependsOn => Some((&mut self.depends_on, None)),
            _ => None,
        }
    }

    /// Types `text` at the caret of the focused text field, over its selection.
    pub(crate) fn type_text(&mut self, text: &str) {
        let mut caret = self.caret;
        let Some((field, max)) = self.text_mut() else {
            return;
        };
        caret.insert(field, text, max);
        self.caret = caret;
        self.clear_error_on(self.focus);
    }

    /// A click in the focused text field: the caret goes to byte `at`, and with `extend`
    /// (Shift) the selection reaches there.
    pub(crate) fn place(&mut self, at: usize, extend: bool) {
        let mut caret = self.caret;
        if let Some((field, _)) = self.text_mut() {
            caret.place(field, at, extend);
        }
        self.caret = caret;
    }

    /// An editing key in the focused text field (the arrows, Home and End, Backspace and
    /// Delete, by word and with Shift, select all): whether it was one.
    pub(crate) fn edit_key(&mut self, ks: &gpui::Keystroke) -> bool {
        let multiline = self.focus == Field::Goal;
        let mut caret = self.caret;
        let Some((field, _)) = self.text_mut() else {
            return false;
        };
        let used = caret.key(field, ks, multiline);
        self.caret = caret;
        if used == Some(true) {
            self.clear_error_on(self.focus);
        }
        used.is_some()
    }

    /// Moves the focused choice field by `step` (left is -1, right +1).
    pub(crate) fn step(&mut self, step: isize) {
        let shift = |at: usize, n: usize| -> usize {
            if n == 0 {
                return 0;
            }
            let n = isize::try_from(n).unwrap_or(isize::MAX);
            let at = isize::try_from(at).unwrap_or(0);
            usize::try_from((at + step).rem_euclid(n)).unwrap_or(0)
        };
        match self.focus {
            Field::Ask => self.ask = !self.ask,
            Field::Project => self.pick_project(shift(self.project, self.projects.len())),
            Field::Workspaces => {
                let n = self.project().map_or(0, |p| p.workspace_picks.len()) + 1;
                self.ws_cursor = shift(self.ws_cursor, n);
            }
            Field::Priority => {
                let at = self.priority.map_or(0, |p| usize::from(p) + 1);
                self.priority = shift(at, 6).checked_sub(1).and_then(|p| p.try_into().ok());
            }
            Field::Profile => {
                let at = self
                    .profile
                    .and_then(|p| PROFILES.iter().position(|(code, _)| *code == p))
                    .map_or(0, |i| i + 1);
                self.profile = shift(at, PROFILES.len() + 1)
                    .checked_sub(1)
                    .and_then(|i| PROFILES.get(i))
                    .map(|(code, _)| *code);
            }
            // The level needs the project's: [`Self::step_level`].
            Field::Goal | Field::DependsOn | Field::Autonomy => {}
        }
    }

    /// The level it runs at in a project that has `own`.
    #[must_use]
    pub(crate) fn level(&self, own: &'static Level) -> &'static Level {
        self.autonomy.map_or(own, crate::autonomy::level)
    }

    /// Picks the level at `index`; the project's own (`own`) is the same as picking none.
    pub(crate) fn pick_level(&mut self, index: usize, own: &Level) {
        if let Some(l) = LEVELS.get(index) {
            self.autonomy = (l.code != own.code).then_some(l.code);
        }
    }

    /// Moves the level by `step`, wrapping.
    pub(crate) fn step_level(&mut self, step: isize, own: &'static Level) {
        let now = self.level(own);
        let at = LEVELS.iter().position(|l| l == now).unwrap_or(0);
        self.pick_level(crate::keys::wrap(at, step, LEVELS.len()), own);
    }

    /// Gives the keys to `field`, or back to the text when it has them already.
    pub(crate) fn open(&mut self, field: Field) {
        let shut = self.focus == field || (field.is_more() && self.focus.is_more());
        self.focus = if shut { Field::Goal } else { field };
        self.caret.reset();
    }

    /// What was set under More, in a few words; empty when nothing was.
    #[must_use]
    pub(crate) fn more_set(&self) -> String {
        let mut set: Vec<String> = Vec::new();
        if !self.workspaces.is_empty() {
            set.push(self.workspaces.join(", "));
        }
        set.extend(self.priority.map(|p| format!("P{p}")));
        let waits = self
            .depends_on
            .split([',', ' '])
            .filter(|k| !k.is_empty())
            .count();
        if waits > 0 {
            set.push(format!("waits for {waits}"));
        }
        set.extend(self.profile.and_then(|p| {
            let (_, name) = PROFILES.iter().find(|(code, _)| *code == p)?;
            Some((*name).to_owned())
        }));
        set.join(" · ")
    }

    /// Space on the Workspaces field: toggles the highlighted chip.
    pub(crate) fn toggle_workspace(&mut self) {
        if self.ws_cursor == 0 {
            self.workspaces.clear();
            return;
        }
        let Some(code) = self
            .project()
            .and_then(|p| p.workspace_picks.get(self.ws_cursor - 1))
            .map(|w| w.code.clone())
        else {
            return;
        };
        if let Some(i) = self.workspaces.iter().position(|c| *c == code) {
            self.workspaces.remove(i);
        } else {
            self.workspaces.push(code);
        }
        self.clear_error_on(Field::Workspaces);
    }

    /// Picks project `index`; its workspaces start over.
    pub(crate) fn pick_project(&mut self, index: usize) {
        if index < self.projects.len() && index != self.project {
            self.project = index;
            self.workspaces.clear();
            self.ws_cursor = 0;
        }
    }

    /// The project's workspace picks.
    #[must_use]
    pub(crate) fn workspace_picks(&self) -> &[Pick] {
        self.project().map_or(&[], |p| p.workspace_picks.as_slice())
    }

    fn clear_error_on(&mut self, field: Field) {
        if self.error.as_ref().is_some_and(|e| e.field == field) {
            self.error = None;
        }
    }

    /// Whether it holds text that closing it would lose.
    pub(crate) fn typed(&self) -> bool {
        !(self.goal.trim().is_empty() && self.depends_on.trim().is_empty())
    }

    /// The `task.create` parameters, or the first field to fix. `known` are the task keys the
    /// app knows of (a dependency must name one).
    ///
    /// # Errors
    ///
    /// [`Invalid`] for an empty or too long goal, no project, a workspace the project hasn't
    /// got, a priority out of range, or a dependency that isn't a known task key.
    pub(crate) fn validate(&self, known: &[String]) -> Result<TaskCreateParams, Invalid> {
        let bad = |field, message: &str| Invalid {
            field,
            message: message.to_owned(),
        };
        let goal = self.goal.trim();
        if goal.is_empty() {
            return Err(bad(Field::Goal, "Type what you want done first."));
        }
        if goal.chars().count() > GOAL_MAX {
            return Err(bad(Field::Goal, "The text is too long."));
        }
        let project = self
            .project()
            .ok_or_else(|| bad(Field::Project, "Open a project folder first."))?;
        for w in &self.workspaces {
            if project.workspace_picks.iter().all(|p| p.code != *w) {
                return Err(Invalid {
                    field: Field::Workspaces,
                    message: format!("{} has no workspace {w}.", project.name),
                });
            }
        }
        if self.priority.is_some_and(|p| p > 4) {
            return Err(bad(Field::Priority, "Priority runs from P0 to P4."));
        }
        let mut depends_on: Vec<String> = Vec::new();
        for key in self
            .depends_on
            .split(|c: char| c == ',' || c.is_whitespace())
            .map(|k| k.trim_start_matches('@'))
            .filter(|k| !k.is_empty())
        {
            let key = key.to_uppercase();
            if !is_task_key(&key) {
                return Err(Invalid {
                    field: Field::DependsOn,
                    message: format!("{key} isn't a task key (like SHOP-12)."),
                });
            }
            if !known.contains(&key) {
                return Err(Invalid {
                    field: Field::DependsOn,
                    message: format!("No task {key}."),
                });
            }
            if !depends_on.contains(&key) {
                depends_on.push(key);
            }
        }
        Ok(TaskCreateParams {
            autonomy: self.autonomy.map(str::to_owned),
            project: Some(project.key.clone()),
            goal: goal.to_owned(),
            mode: Some(MODES[usize::from(self.ask)].to_owned()),
            priority: self.priority,
            workspaces: self.workspaces.clone(),
            depends_on,
            profile: self.profile.map(str::to_owned),
        })
    }
}

/// `PREFIX-N`: letters and digits starting with a letter, a dash, then digits.
fn is_task_key(key: &str) -> bool {
    let Some((prefix, no)) = key.rsplit_once('-') else {
        return false;
    };
    prefix
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && prefix.chars().all(|c| c.is_ascii_alphanumeric())
        && !no.is_empty()
        && no.chars().all(|c| c.is_ascii_digit())
}

impl crate::keys::TextForm for NewTaskForm {
    fn type_text(&mut self, text: &str) {
        NewTaskForm::type_text(self, text);
    }

    /// What copy and cut take: the selection, or the whole field with nothing selected.
    fn field_text(&self) -> Option<String> {
        let text = match self.focus {
            Field::Goal => &self.goal,
            Field::DependsOn => &self.depends_on,
            _ => return None,
        };
        Some(self.caret.selected(text).unwrap_or(text).to_owned())
    }

    fn clear_field(&mut self) {
        let mut caret = self.caret;
        if let Some((field, _)) = self.text_mut() {
            caret.cut(field);
        }
        self.caret = caret;
    }

    fn multiline(&self) -> bool {
        self.focus == Field::Goal
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn pick(code: &str, name: &str) -> Pick {
        Pick {
            code: code.into(),
            name: name.into(),
        }
    }

    fn projects() -> Vec<ProjectInfo> {
        vec![
            ProjectInfo {
                id: "p1".into(),
                name: "Shop".into(),
                key: "SHOP".into(),
                workspaces: 2,
                workspace_picks: vec![pick("be", "Backend"), pick("fe", "Frontend")],
            },
            ProjectInfo {
                id: "p2".into(),
                name: "Docs".into(),
                key: "DOCS".into(),
                ..ProjectInfo::default()
            },
        ]
    }

    fn known() -> Vec<String> {
        vec!["SHOP-1".into(), "SHOP-7".into()]
    }

    #[test]
    fn a_goal_is_needed_and_is_all_the_defaults_need() {
        let mut f = NewTaskForm::new(projects(), Some("p1"));
        let err = f.validate(&known()).unwrap_err();
        assert_eq!(err.field, Field::Goal);
        f.type_text("  ");
        assert_eq!(f.validate(&known()).unwrap_err().field, Field::Goal);
        f.type_text("Add CSV export");
        let p = f.validate(&known()).unwrap();
        assert_eq!(
            p,
            TaskCreateParams {
                project: Some("SHOP".into()),
                goal: "Add CSV export".into(),
                mode: Some("rewrite".into()),
                ..TaskCreateParams::default()
            }
        );
    }

    #[test]
    fn every_field_reaches_the_parameters() {
        let mut f = NewTaskForm::new(projects(), Some("p1"));
        f.type_text("Export orders");
        f.tab(false);
        assert_eq!(f.focus, Field::Project);
        f.tab(false);
        assert_eq!(f.focus, Field::Autonomy);
        f.step_level(1, &LEVELS[1]);
        f.tab(false);
        assert_eq!(f.focus, Field::Ask);
        f.step(1);
        f.tab(false);
        assert_eq!(f.focus, Field::Workspaces);
        f.step(1);
        f.toggle_workspace();
        f.step(1);
        f.toggle_workspace();
        f.toggle_workspace();
        f.toggle_workspace();
        f.tab(false);
        f.step(1);
        f.tab(false);
        f.type_text("shop-1, @SHOP-7 shop-1");
        assert_eq!(f.focus, Field::DependsOn);
        f.tab(false);
        assert_eq!(f.focus, Field::Profile);
        f.step(-1);
        let p = f.validate(&known()).unwrap();
        assert_eq!(p.workspaces, ["be", "fe"]);
        assert_eq!(p.priority, Some(0));
        // Left of "the project's" wraps to Performance.
        assert_eq!(p.profile.as_deref(), Some("performance"));
        assert_eq!(p.mode.as_deref(), Some("goal"));
        assert_eq!(p.autonomy.as_deref(), Some("every_step"));
        assert_eq!(p.depends_on, ["SHOP-1", "SHOP-7"]);
        // Tab wraps; shift-Tab goes back.
        f.tab(false);
        assert_eq!(f.focus, Field::Goal);
        f.tab(true);
        assert_eq!(f.focus, Field::Profile);
    }

    #[test]
    fn a_level_is_sent_only_when_it_is_not_the_projects() {
        let own = &LEVELS[1];
        let mut f = NewTaskForm::new(projects(), Some("p1"));
        assert_eq!(f.level(own), own);
        f.pick_level(0, own);
        assert_eq!((f.autonomy, f.level(own)), (Some("when_stuck"), &LEVELS[0]));
        f.pick_level(1, own);
        assert_eq!(f.autonomy, None);
        f.step_level(-1, own);
        f.step_level(-1, own);
        assert_eq!(f.autonomy, Some("every_step"));
    }

    #[test]
    fn a_chip_opens_its_choices_and_shuts_them_again() {
        let mut f = NewTaskForm::new(projects(), Some("p1"));
        f.type_text("Fix it");
        f.open(Field::Autonomy);
        assert_eq!(f.focus, Field::Autonomy);
        f.open(Field::Autonomy);
        assert_eq!(f.focus, Field::Goal);
        f.type_text(" now");
        assert_eq!(f.goal, "Fix it now", "the caret is back at the end");
        f.focus = Field::Priority;
        f.open(Field::Workspaces);
        assert_eq!(f.focus, Field::Goal);
        // The More chip says what is set under it.
        assert_eq!(f.more_set(), "");
        f.workspaces = vec!["be".into()];
        f.priority = Some(1);
        f.depends_on = "SHOP-1, SHOP-7".into();
        f.profile = Some("economy");
        assert_eq!(f.more_set(), "be · P1 · waits for 2 · Economy");
    }

    #[test]
    fn bad_fields_are_named() {
        let mut f = NewTaskForm::new(projects(), None);
        f.type_text("x");
        f.depends_on = "SHOP".into();
        assert_eq!(f.validate(&known()).unwrap_err().field, Field::DependsOn);
        f.depends_on = "SHOP-99".into();
        let err = f.validate(&known()).unwrap_err();
        assert_eq!(err.message, "No task SHOP-99.");
        f.depends_on.clear();
        f.workspaces = vec!["zz".into()];
        assert_eq!(f.validate(&known()).unwrap_err().field, Field::Workspaces);
        f.workspaces.clear();
        f.priority = Some(7);
        assert_eq!(f.validate(&known()).unwrap_err().field, Field::Priority);
        let none = NewTaskForm {
            goal: "x".into(),
            ..NewTaskForm::new(Vec::new(), None)
        };
        assert_eq!(none.validate(&known()).unwrap_err().field, Field::Project);
    }

    #[test]
    fn switching_project_starts_its_picks_over_and_one_project_hides_the_field() {
        let mut f = NewTaskForm::new(projects(), Some("p1"));
        f.workspaces = vec!["be".into()];
        f.pick_project(1);
        assert!(f.workspaces.is_empty());
        assert_eq!(f.project().map(|p| p.key.as_str()), Some("DOCS"));
        let one = NewTaskForm::new(projects()[..1].to_vec(), None);
        assert!(!one.fields().contains(&Field::Project));
        // Typing only reaches text fields, and the goal has a limit.
        let mut g = NewTaskForm::new(projects(), None);
        g.focus = Field::Priority;
        g.type_text("3");
        assert!(g.goal.is_empty());
        g.focus = Field::Goal;
        g.type_text(&"a".repeat(GOAL_MAX + 5));
        assert_eq!(g.goal.chars().count(), GOAL_MAX);
    }

    #[test]
    fn task_keys() {
        assert!(is_task_key("SHOP-12"));
        assert!(is_task_key("A1-3"));
        assert!(!is_task_key("SHOP-"));
        assert!(!is_task_key("-3"));
        assert!(!is_task_key("1A-3"));
        assert!(!is_task_key("SHOP12"));
    }
}
