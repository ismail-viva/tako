//! The Activity screen's view model (pure): the filters as takod's `activity.feed` params, and
//! the feed's entries as rows grouped by how long ago they happened.

use tako_proto::setup::{FeedEntry, FeedParams};

use crate::dashboard::model::{age, describe};

/// The kind chips: the entity type each picks, and its label. The first picks every kind.
pub(crate) const KINDS: &[(&str, &str)] = &[
    ("", "All"),
    ("task", "Tasks"),
    ("session", "Sessions"),
    ("work_item", "Work items"),
    ("check_run", "Checks"),
    ("approval", "Approvals"),
    ("message", "Messages"),
    ("setting", "Settings"),
    ("agent", "Agents"),
    ("project", "Projects"),
];

/// One choice of a filter: an id takod matches and the label the screen shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Choice {
    /// The id sent to takod.
    pub(crate) id: String,
    /// What the screen shows.
    pub(crate) label: String,
}

impl Choice {
    /// A choice from its id and label.
    pub(crate) fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
        }
    }
}

/// The screen's filters. `None` means every project, task or agent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Filters {
    /// One project (the current one when the screen opens).
    pub(crate) project: Option<Choice>,
    /// One task.
    pub(crate) task: Option<Choice>,
    /// What one agent did.
    pub(crate) agent: Option<Choice>,
    /// The kind chip, an index into [`KINDS`].
    pub(crate) kind: usize,
}

impl Filters {
    /// The `activity.feed` params these filters ask for.
    #[must_use]
    pub(crate) fn params(&self) -> FeedParams {
        FeedParams {
            project_id: self.project.as_ref().map(|c| c.id.clone()),
            task_id: self.task.as_ref().map(|c| c.id.clone()),
            agent_id: self.agent.as_ref().map(|c| c.id.clone()),
            kind: KINDS
                .get(self.kind)
                .map(|(k, _)| *k)
                .filter(|k| !k.is_empty())
                .map(str::to_owned),
            before: None,
            limit: None,
        }
    }

    /// The kind chip after this one, back to All after the last.
    pub(crate) fn next_kind(&mut self) {
        self.kind = (self.kind + 1) % KINDS.len();
    }

    /// Whether any filter is set.
    #[must_use]
    pub(crate) fn any(&self) -> bool {
        self.project.is_some() || self.task.is_some() || self.agent.is_some() || self.kind > 0
    }
}

/// The choice after `current` in `all`: the first after none, none after the last.
#[must_use]
pub(crate) fn cycle(current: Option<&Choice>, all: &[Choice]) -> Option<Choice> {
    let next = match current {
        None => 0,
        Some(c) => match all.iter().position(|x| x.id == c.id) {
            Some(i) => i + 1,
            None => 0,
        },
    };
    all.get(next).cloned()
}

/// What opening a row goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    /// The task's detail, by key.
    Task(String),
    /// The session's pane, by id and handle.
    Session {
        /// Its id.
        id: String,
        /// Its handle.
        handle: String,
    },
    /// The approval on Needs you, by id.
    Approval(String),
    /// A screen that isn't built yet, or nothing to open.
    Nothing(&'static str),
}

/// Who made an entry, as the avatar shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Actor {
    /// You, from the app or the CLI.
    You,
    /// An agent.
    Agent,
    /// takod itself.
    Tako,
}

/// One row of the feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    /// Its seq.
    pub(crate) seq: i64,
    /// How long ago (`4m`).
    pub(crate) age: String,
    /// Who acted.
    pub(crate) actor: Actor,
    /// Their name (`You`, `Tako`, `Nova`).
    pub(crate) who: String,
    /// The action as stored (`task.status_changed`).
    pub(crate) action: String,
    /// What happened, in words.
    pub(crate) text: String,
    /// What it is about (`SHOP-1`, `nova@SHOP-1.be`, `setting`).
    pub(crate) entity: String,
    /// What Enter opens.
    pub(crate) target: Target,
}

/// A run of rows from one stretch of time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Group {
    /// `Last 15 minutes`, `Earlier today`...
    pub(crate) label: &'static str,
    /// Its rows, newest first.
    pub(crate) rows: Vec<Row>,
}

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// The stretch of time an entry `ago` ms old falls in.
#[must_use]
pub(crate) fn bucket(ago: i64) -> &'static str {
    match ago {
        _ if ago < 15 * MINUTE => "Last 15 minutes",
        _ if ago < HOUR => "Last hour",
        _ if ago < DAY => "Earlier today",
        _ if ago < 2 * DAY => "Yesterday",
        _ if ago < 7 * DAY => "This week",
        _ => "Older",
    }
}

/// An entry as a row.
#[must_use]
pub(crate) fn row(e: &FeedEntry, now: i64) -> Row {
    let (actor, who) = match e.actor_type.as_str() {
        "agent" => (
            Actor::Agent,
            e.actor.clone().unwrap_or_else(|| "Agent".into()),
        ),
        "daemon" => (Actor::Tako, "Tako".into()),
        _ => (Actor::You, "You".into()),
    };
    let mut text = describe(&e.action, None, e.data_json.as_deref());
    if let Some(first) = text.get(..1) {
        text = format!("{}{}", first.to_uppercase(), text.get(1..).unwrap_or(""));
    }
    let entity = e
        .session
        .clone()
        .or_else(|| e.task_key.clone())
        .unwrap_or_else(|| e.entity_type.replace('_', " "));
    let target = match e.entity_type.as_str() {
        "session" => Target::Session {
            id: e.entity_id.clone(),
            handle: e.session.clone().unwrap_or_default(),
        },
        "approval" => Target::Approval(e.entity_id.clone()),
        "agent" => Target::Nothing("Agents"),
        "project" | "workspace" => Target::Nothing("Projects"),
        "setting" => Target::Nothing("Settings"),
        _ => e.task_key.clone().map_or(Target::Nothing(""), Target::Task),
    };
    Row {
        seq: e.seq,
        age: age(now, e.created_at),
        actor,
        who,
        action: e.action.clone(),
        text,
        entity,
        target,
    }
}

/// The entries (newest first) as groups, in the same order.
#[must_use]
pub(crate) fn groups(entries: &[FeedEntry], now: i64) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    for e in entries {
        let label = bucket(now - e.created_at);
        let r = row(e, now);
        match out.last_mut() {
            Some(g) if g.label == label => g.rows.push(r),
            _ => out.push(Group {
                label,
                rows: vec![r],
            }),
        }
    }
    out
}
/// An action as a short label for its chip: `task.status_changed` reads `Status changed`.
#[must_use]
pub(crate) fn action_label(action: &str) -> String {
    let verb = action.rsplit_once('.').map_or(action, |(_, v)| v);
    let words = verb.replace('_', " ");
    let mut chars = words.chars();
    chars.next().map_or_else(String::new, |c| {
        c.to_uppercase().chain(chars).collect::<String>()
    })
}

/// The colour an action's chip takes, by theme token name, after the design's `.kd-*` and
/// `.s-*` colours: red for failures, green for what finished well, else by the entity kind.
#[must_use]
pub(crate) fn action_tone(action: &str) -> &'static str {
    let (kind, verb) = action.rsplit_once('.').unwrap_or(("", action));
    let has = |words: &[&str]| words.iter().any(|w| verb.contains(w));
    if has(&[
        "fail", "error", "reject", "crash", "conflict", "denied", "expired",
    ]) {
        return "red";
    }
    if has(&[
        "pass",
        "approved",
        "merged",
        "done",
        "complete",
        "delivered",
        "answered",
    ]) {
        return "green";
    }
    match kind {
        "task" => "accent",
        "session" => "blue",
        "work_item" | "check_run" => "violet",
        "approval" | "question" => "orange",
        "message" => "violet",
        _ => "gray",
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn entry(seq: i64, kind: &str, at: i64) -> FeedEntry {
        FeedEntry {
            seq,
            project_id: Some("P1".into()),
            actor_type: "daemon".into(),
            action: format!("{kind}.created"),
            entity_type: kind.into(),
            entity_id: format!("E{seq}"),
            created_at: at,
            ..FeedEntry::default()
        }
    }

    fn c(id: &str) -> Choice {
        Choice::new(id, id.to_uppercase())
    }

    /// Each filter reaches its own param; All sends no kind.
    #[test]
    fn filters_become_feed_params() {
        let mut f = Filters::default();
        assert_eq!(f.params(), FeedParams::default());
        assert!(!f.any());
        f.project = Some(c("p1"));
        f.task = Some(c("t1"));
        f.agent = Some(c("a1"));
        f.kind = 2;
        let p = f.params();
        assert_eq!(p.project_id.as_deref(), Some("p1"));
        assert_eq!(p.task_id.as_deref(), Some("t1"));
        assert_eq!(p.agent_id.as_deref(), Some("a1"));
        assert_eq!(p.kind.as_deref(), Some("session"));
        assert!(f.any());
    }

    /// The kind chip goes round every kind and back to All; a choice cycles through its list
    /// and back to none, and starts again when its choice is gone.
    #[test]
    fn filters_cycle() {
        let mut f = Filters::default();
        let mut seen = Vec::new();
        for _ in 0..KINDS.len() {
            f.next_kind();
            seen.push(f.params().kind);
        }
        assert_eq!(seen.last(), Some(&None), "back to All");
        assert_eq!(seen.iter().filter(|k| k.is_some()).count(), KINDS.len() - 1);

        let all = [c("a"), c("b")];
        let one = cycle(None, &all);
        assert_eq!(one.as_ref().map(|x| x.id.as_str()), Some("a"));
        let two = cycle(one.as_ref(), &all);
        assert_eq!(two.as_ref().map(|x| x.id.as_str()), Some("b"));
        assert_eq!(cycle(two.as_ref(), &all), None, "none after the last");
        assert_eq!(cycle(Some(&c("gone")), &all), Some(c("a")));
        assert_eq!(cycle(None, &[]), None);
    }

    /// Rows say who acted, what happened and what it is about, and open the right thing.
    #[test]
    fn rows_name_the_actor_entity_and_target() {
        let now = 10 * DAY;
        let mut task = entry(5, "task", now - 2 * MINUTE);
        task.action = "task.status_changed".into();
        task.data_json = Some(r#"{"from":"todo","to":"in_progress"}"#.into());
        task.task_key = Some("SHOP-1".into());
        task.actor_type = "agent".into();
        task.actor = Some("Atlas".into());
        let r = row(&task, now);
        assert_eq!(r.who, "Atlas");
        assert_eq!(r.actor, Actor::Agent);
        assert_eq!(r.text, "Moved to In progress");
        assert_eq!(r.entity, "SHOP-1");
        assert_eq!(r.age, "2m");
        assert_eq!(r.target, Target::Task("SHOP-1".into()));

        let mut session = entry(4, "session", now);
        session.session = Some("nova@SHOP-1.be".into());
        session.task_key = Some("SHOP-1".into());
        let r = row(&session, now);
        assert_eq!((r.who.as_str(), r.actor), ("Tako", Actor::Tako));
        assert_eq!(r.entity, "nova@SHOP-1.be");
        assert_eq!(
            r.target,
            Target::Session {
                id: "E4".into(),
                handle: "nova@SHOP-1.be".into()
            }
        );

        let mut check = entry(3, "check_run", now);
        check.task_key = Some("SHOP-1".into());
        assert_eq!(row(&check, now).target, Target::Task("SHOP-1".into()));
        let mut setting = entry(2, "setting", now);
        setting.actor_type = "user".into();
        let r = row(&setting, now);
        assert_eq!((r.who.as_str(), r.entity.as_str()), ("You", "setting"));
        assert_eq!(r.target, Target::Nothing("Settings"));
        assert_eq!(
            row(&entry(1, "approval", now), now).target,
            Target::Approval("E1".into())
        );
    }

    /// Entries keep their order and fall into stretches of time.
    #[test]
    fn groups_by_time_in_order() {
        let now = 10 * DAY;
        let ages = [
            0,
            14 * MINUTE,
            20 * MINUTE,
            3 * HOUR,
            DAY + HOUR,
            3 * DAY,
            9 * DAY,
        ];
        let entries: Vec<_> = ages
            .iter()
            .enumerate()
            .map(|(i, a)| entry(100 - i as i64, "task", now - a))
            .collect();
        let g = groups(&entries, now);
        let labels: Vec<_> = g.iter().map(|g| (g.label, g.rows.len())).collect();
        assert_eq!(
            labels,
            [
                ("Last 15 minutes", 2),
                ("Last hour", 1),
                ("Earlier today", 1),
                ("Yesterday", 1),
                ("This week", 1),
                ("Older", 1)
            ]
        );
        let seqs: Vec<_> = g
            .iter()
            .flat_map(|g| g.rows.iter().map(|r| r.seq))
            .collect();
        assert_eq!(seqs, [100, 99, 98, 97, 96, 95, 94]);
        assert_eq!(bucket(-5), "Last 15 minutes", "a clock a little ahead");
    }

    #[test]
    fn actions_read_as_coloured_chips() {
        assert_eq!(action_label("task.status_changed"), "Status changed");
        assert_eq!(action_label("created"), "Created");
        assert_eq!(action_tone("task.status_changed"), "accent");
        assert_eq!(action_tone("session.failed"), "red");
        assert_eq!(action_tone("work_item.merged"), "green");
        assert_eq!(action_tone("approval.created"), "orange");
        assert_eq!(action_tone("setting.changed"), "gray");
    }
}
