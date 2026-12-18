//! The New task overlay's form, free of GPUI: what you picked, which field has the keys, and
//! the `task.create` parameters it validates into (the same call `tako task new` makes).

use tako_proto::setup::TaskCreateParams;

use crate::store::{Pick, ProjectInfo};

/// The longest goal accepted, in characters.
pub(crate) const GOAL_MAX: usize = 10_000;

/// A field of the form, in Tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field {
    /// The goal text.
    Goal,
    /// Which project (only with more than one).
    Project,
    /// Which workspaces, or let the planner choose.
    Workspaces,
    /// The work mode.
    Mode,
    /// P0 to P4.
    Priority,
    /// Task keys it waits for.
    DependsOn,
    /// Plan approval: the policy, always or never.
    PlanApproval,
}

impl Field {
    /// Every field in Tab order.
    pub(crate) const ALL: [Self; 7] = [
        Self::Goal,
        Self::Project,
        Self::Workspaces,
        Self::Mode,
        Self::Priority,
        Self::DependsOn,
        Self::PlanApproval,
    ];

    /// Its label.
    #[must_use]
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Goal => "Goal",
            Self::Project => "Project",
            Self::Workspaces => "Workspaces",
            Self::Mode => "Work mode",
            Self::Priority => "Priority",
            Self::DependsOn => "Depends on",
            Self::PlanApproval => "Plan approval",
        }
    }

    /// Whether typed text goes into it.
    #[must_use]
    pub(crate) const fn takes_text(self) -> bool {
        matches!(self, Self::Goal | Self::DependsOn)
    }
}

/// The plan approval override.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum PlanApproval {
    /// The work mode, then `automation.plan_approval`, decide.
    #[default]
    Policy,
    /// You approve the plan.
    Always,
    /// Agents start without a plan approval.
    Never,
}

impl PlanApproval {
    /// Every choice, in order.
    pub(crate) const ALL: [Self; 3] = [Self::Policy, Self::Always, Self::Never];

    /// What the segment says.
    #[must_use]
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Policy => "Policy",
            Self::Always => "Always",
            Self::Never => "Never",
        }
    }

    /// The `plan_approval` takod is sent.
    #[must_use]
    pub(crate) const fn value(self) -> Option<bool> {
        match self {
            Self::Policy => None,
            Self::Always => Some(true),
            Self::Never => Some(false),
        }
    }
}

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
    /// Chosen workspace codes; empty lets the planner choose.
    pub(crate) workspaces: Vec<String>,
    /// The highlighted workspace chip: 0 is "Let the planner choose", then each workspace.
    pub(crate) ws_cursor: usize,
    /// The chosen work mode's code; `None` is the project's default.
    pub(crate) mode: Option<String>,
    /// 0 (highest) to 4.
    pub(crate) priority: u8,
    /// Task keys, as typed (comma or space between them).
    pub(crate) depends_on: String,
    /// The plan approval override.
    pub(crate) plan: PlanApproval,
    /// The field with the keys.
    pub(crate) focus: Field,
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
            workspaces: Vec::new(),
            ws_cursor: 0,
            mode: None,
            priority: 2,
            depends_on: String::new(),
            plan: PlanApproval::Policy,
            focus: Field::Goal,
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
    }

    /// Types `text` into the focused text field.
    pub(crate) fn type_text(&mut self, text: &str) {
        match self.focus {
            Field::Goal => {
                let room = GOAL_MAX.saturating_sub(self.goal.chars().count());
                self.goal.extend(text.chars().take(room));
            }
            Field::DependsOn => self.depends_on.push_str(text),
            _ => return,
        }
        self.clear_error_on(self.focus);
    }

    /// Deletes the last character of the focused text field.
    pub(crate) fn backspace(&mut self) {
        match self.focus {
            Field::Goal => {
                self.goal.pop();
            }
            Field::DependsOn => {
                self.depends_on.pop();
            }
            _ => {}
        }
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
            Field::Project => self.pick_project(shift(self.project, self.projects.len())),
            Field::Workspaces => {
                let n = self.project().map_or(0, |p| p.workspace_picks.len()) + 1;
                self.ws_cursor = shift(self.ws_cursor, n);
            }
            Field::Mode => {
                let codes = self.mode_codes();
                let at = codes.iter().position(|c| *c == self.mode).unwrap_or(0);
                self.mode = codes[shift(at, codes.len())].clone();
            }
            Field::Priority => {
                self.priority = u8::try_from(shift(self.priority.into(), 5)).unwrap_or(2)
            }
            Field::PlanApproval => {
                let at = PlanApproval::ALL
                    .iter()
                    .position(|p| *p == self.plan)
                    .unwrap_or(0);
                self.plan = PlanApproval::ALL[shift(at, PlanApproval::ALL.len())];
            }
            Field::Goal | Field::DependsOn => {}
        }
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

    /// Picks project `index`; its workspaces and work mode start over.
    pub(crate) fn pick_project(&mut self, index: usize) {
        if index < self.projects.len() && index != self.project {
            self.project = index;
            self.workspaces.clear();
            self.ws_cursor = 0;
            self.mode = None;
        }
    }

    /// Picks work mode `code` (`None`: the default).
    pub(crate) fn pick_mode(&mut self, code: Option<String>) {
        self.mode = code;
    }

    /// The mode chips' codes: the default first, then the project's modes.
    #[must_use]
    pub(crate) fn mode_codes(&self) -> Vec<Option<String>> {
        let mut out = vec![None];
        if let Some(p) = self.project() {
            out.extend(p.modes.iter().map(|m| Some(m.code.clone())));
        }
        out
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

    /// The `task.create` parameters, or the first field to fix. `known` are the task keys the
    /// app knows of (a dependency must name one).
    ///
    /// # Errors
    ///
    /// [`Invalid`] for an empty or too long goal, no project, a workspace or work mode the
    /// project hasn't got, a priority out of range, or a dependency that isn't a known task key.
    pub(crate) fn validate(&self, known: &[String]) -> Result<TaskCreateParams, Invalid> {
        let bad = |field, message: &str| Invalid {
            field,
            message: message.to_owned(),
        };
        let goal = self.goal.trim();
        if goal.is_empty() {
            return Err(bad(Field::Goal, "Describe the goal first."));
        }
        if goal.chars().count() > GOAL_MAX {
            return Err(bad(Field::Goal, "The goal is too long."));
        }
        let project = self.project().ok_or_else(|| {
            bad(
                Field::Project,
                "Create a project first (tako project create).",
            )
        })?;
        for w in &self.workspaces {
            if project.workspace_picks.iter().all(|p| p.code != *w) {
                return Err(Invalid {
                    field: Field::Workspaces,
                    message: format!("{} has no workspace {w}.", project.name),
                });
            }
        }
        if let Some(m) = &self.mode
            && project.modes.iter().all(|p| p.code != *m)
        {
            return Err(Invalid {
                field: Field::Mode,
                message: format!("{} has no work mode {m}.", project.name),
            });
        }
        if self.priority > 4 {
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
            project: Some(project.key.clone()),
            goal: goal.to_owned(),
            priority: Some(self.priority),
            work_mode: self.mode.clone(),
            workspaces: self.workspaces.clone(),
            depends_on,
            plan_approval: self.plan.value(),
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

    fn field_text(&self) -> Option<String> {
        match self.focus {
            Field::Goal => Some(self.goal.clone()),
            Field::DependsOn => Some(self.depends_on.clone()),
            _ => None,
        }
    }

    fn clear_field(&mut self) {
        match self.focus {
            Field::Goal => self.goal.clear(),
            Field::DependsOn => self.depends_on.clear(),
            _ => {}
        }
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
                modes: vec![pick("standard", "Standard"), pick("tdd", "TDD")],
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
                priority: Some(2),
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
        assert_eq!(f.focus, Field::Workspaces);
        f.step(1);
        f.toggle_workspace();
        f.step(1);
        f.toggle_workspace();
        f.toggle_workspace();
        f.toggle_workspace();
        f.tab(false);
        f.step(2);
        f.tab(false);
        f.step(-2);
        f.tab(false);
        f.type_text("shop-1, @SHOP-7 shop-1");
        f.tab(false);
        f.step(1);
        assert_eq!(f.focus, Field::PlanApproval);
        let p = f.validate(&known()).unwrap();
        assert_eq!(p.workspaces, ["be", "fe"]);
        assert_eq!(p.work_mode.as_deref(), Some("tdd"));
        assert_eq!(p.priority, Some(0));
        assert_eq!(p.depends_on, ["SHOP-1", "SHOP-7"]);
        assert_eq!(p.plan_approval, Some(true));
        // Tab wraps; shift-Tab goes back.
        f.tab(false);
        assert_eq!(f.focus, Field::Goal);
        f.tab(true);
        assert_eq!(f.focus, Field::PlanApproval);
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
        f.mode = Some("nope".into());
        assert_eq!(f.validate(&known()).unwrap_err().field, Field::Mode);
        f.mode = None;
        f.workspaces = vec!["zz".into()];
        assert_eq!(f.validate(&known()).unwrap_err().field, Field::Workspaces);
        f.workspaces.clear();
        f.priority = 7;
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
        f.mode = Some("tdd".into());
        f.pick_project(1);
        assert_eq!((f.workspaces.len(), f.mode.clone()), (0, None));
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
