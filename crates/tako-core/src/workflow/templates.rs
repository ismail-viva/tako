//! The built-in workflows, each drawn as three graphs: the seven from the multi-workspace spec,
//! plus the generic fallback the resolver uses when nothing else matches. The seed publishes
//! them as global workflow definitions; Duplicate copies one into a project or global
//! definition.
//!
//! The three graphs follow one idea:
//!
//! - Economy: one agent does the thinking and the work, one other checks it, and nobody asks
//!   anybody. A failed check goes back once.
//! - Balanced: every kind of work has its agent, neighbouring stages of one role share a
//!   session, and Developer and Tester may ask each other. A failed check goes back twice.
//! - Performance: more checks, more pairs that may ask each other, and a Reviewer who may ask
//!   anyone on the task. A failed check goes back three times.
//!
//! A failed check always goes back to the Developer: to Build (or Fix) when that stage stands
//! alone, else to a Fix stage beside the check, so a way back never plans everything again.

use crate::role::{DEVELOPER, LEAD, REVIEWER, TESTER};

use super::edge::{self, TemplateKind};
use super::handoff::{Output, START};
use super::{
    Condition, END, Edge, EdgeKind, ExecutionMode, FailureAction, Graph, Group, Profile, Stage,
    StageType, WorkflowDoc,
};

/// One built-in workflow.
#[derive(Debug, Clone, Copy)]
pub struct Template {
    /// Stable code, e.g. `tdd`.
    pub code: &'static str,
    /// What the gallery shows.
    pub name: &'static str,
    /// One line on when to use it.
    pub description: &'static str,
    /// Builds one profile's graph.
    graph: fn(Profile) -> Graph,
}

impl Template {
    /// The whole workflow: a graph of its own for every profile.
    #[must_use]
    pub fn doc(&self) -> WorkflowDoc {
        let mut doc = WorkflowDoc::new((self.graph)(Profile::Balanced));
        if self.code != LEGACY.code {
            for profile in [Profile::Economy, Profile::Performance] {
                doc.set(profile, Some((self.graph)(profile)));
            }
        }
        doc
    }
}

/// The generic fallback, the last level of workflow resolution.
pub const GENERIC: &str = "generic";

/// The 7 templates in the spec's order, then the generic fallback.
pub const ALL: &[Template] = &[
    Template {
        code: "standard",
        name: "Standard Development",
        description: "Analyze, plan, build, test, review and validate",
        graph: standard,
    },
    Template {
        code: "tdd",
        name: "TDD",
        description: "Tests first, then build until they pass",
        graph: tdd,
    },
    Template {
        code: "bug_fix",
        name: "Bug Fix",
        description: "Reproduce the bug, add a regression test, fix it",
        graph: bug_fix,
    },
    Template {
        code: "debug",
        name: "Debug",
        description: "Reproduce, investigate, fix and validate",
        graph: debug,
    },
    Template {
        code: "refactor",
        name: "Refactoring",
        description: "Restructure code without changing behaviour",
        graph: refactor,
    },
    Template {
        code: "pr_review",
        name: "PR Review",
        description: "Review a change and write feedback",
        graph: pr_review,
    },
    Template {
        code: "quick",
        name: "Quick Task",
        description: "Small changes with the fewest stages",
        graph: quick,
    },
    Template {
        code: GENERIC,
        name: "Generic",
        description: "Fallback when no workflow is set: analyze, build, test, validate",
        graph: generic,
    },
];

/// The old fixed pipeline (implement, test, review, fix, verify) as a workflow: tasks that were
/// already running when the flow changed finish on it (migration 0008). Not in the gallery, and
/// one graph serves every profile.
pub const LEGACY: Template = Template {
    code: "legacy",
    name: "Legacy pipeline",
    description: "The fixed flow before workflows: implement, test, review, fix, verify",
    graph: legacy,
};

/// The template with `code`, the legacy pipeline included.
#[must_use]
pub fn by_code(code: &str) -> Option<&'static Template> {
    ALL.iter()
        .chain(std::iter::once(&LEGACY))
        .find(|t| t.code == code)
}

/// A hand-off to the next node.
const HAND: EdgeKind = EdgeKind::HandOff;
/// A Collaborate edge to the next node.
const ASK: EdgeKind = EdgeKind::Collaborate;

/// The key of the stage a failed check goes to where Build doesn't stand alone.
const FIX: &str = "fix";

/// How often a failed check may send the work back.
const fn tries(profile: Profile) -> u32 {
    match profile {
        Profile::Economy => 1,
        Profile::Balanced => 2,
        Profile::Performance => 3,
    }
}

/// A stage, or a group's stages, with the one role that runs it.
struct Node {
    /// A group's key and name.
    group: Option<(&'static str, &'static str)>,
    /// None for an approval, which is yours.
    role: Option<&'static str>,
    stages: Vec<Stage>,
}

fn one(role: &'static str, stage: Stage) -> Node {
    Node {
        group: None,
        role: Some(role),
        stages: vec![stage],
    }
}

fn group(
    key: &'static str,
    name: &'static str,
    role: &'static str,
    stages: impl IntoIterator<Item = Stage>,
) -> Node {
    Node {
        group: Some((key, name)),
        role: Some(role),
        stages: stages.into_iter().collect(),
    }
}

/// A graph being drawn.
struct Drawing {
    profile: Profile,
    graph: Graph,
}

/// `nodes` one after the other; `links` has the kind of the edge between each two.
fn draw(profile: Profile, nodes: Vec<Node>, links: &[EdgeKind]) -> Drawing {
    debug_assert_eq!(nodes.len(), links.len() + 1);
    let mut graph = Graph::default();
    let mut from = START.to_owned();
    let mut links = links.iter();
    let mut kind = HAND;
    for node in nodes {
        let key = match (node.group, node.role) {
            (Some((key, name)), Some(role)) => {
                let members: Vec<String> = node.stages.iter().map(|s| s.key.clone()).collect();
                for pair in members.windows(2) {
                    graph.edges.push(Edge {
                        kind: EdgeKind::Continue,
                        ..Edge::new(&pair[0], &pair[1])
                    });
                }
                graph.stages.extend(node.stages);
                graph.groups.push(Group {
                    key: key.to_owned(),
                    name: name.to_owned(),
                    role: role.to_owned(),
                    stages: members,
                });
                key.to_owned()
            }
            (_, role) => {
                let mut last = String::new();
                for mut stage in node.stages {
                    stage.role = role.map(ToOwned::to_owned);
                    last.clone_from(&stage.key);
                    graph.stages.push(stage);
                }
                last
            }
        };
        graph.edges.push(Edge {
            kind,
            ..Edge::new(&from, &key)
        });
        kind = links.next().copied().unwrap_or(HAND);
        from = key;
    }
    graph.edges.push(Edge::new(&from, END));
    Drawing { profile, graph }
}

impl Drawing {
    /// The kind of an edge the work goes back or round on: a Developer and a Tester may ask
    /// each other, except in Economy.
    fn between(&self, a: &str, b: &str) -> EdgeKind {
        let roles = [self.graph.role_of(a), self.graph.role_of(b)];
        let pair = roles.contains(&Some(DEVELOPER)) && roles.contains(&Some(TESTER));
        if pair && self.profile != Profile::Economy {
            ASK
        } else {
            HAND
        }
    }

    /// Each of `checks` goes back to `to` when it fails, as often as the profile allows.
    fn back(mut self, checks: &[&str], to: &str) -> Self {
        for check in checks {
            let edge = Edge {
                kind: self.between(check, to),
                on: Condition::Fail,
                max_tries: Some(tries(self.profile)),
                ..Edge::new(check, to)
            };
            self.graph.edges.push(edge);
        }
        self
    }

    /// Adds a Fix stage for the Developer: each of `checks` goes to it when it fails, and from
    /// it the work goes to `check` again.
    fn fix(mut self, checks: &[&str], check: &str) -> Self {
        let mut fix = Stage::new(FIX, "Fix", StageType::Fix);
        fix.role = Some(DEVELOPER.to_owned());
        // It only runs when a check fails, and that check has the last word on it.
        fix.optional = true;
        fix.on_failure = FailureAction::Skip;
        // Right after its check in the list.
        let at = self
            .graph
            .stages
            .iter()
            .position(|s| s.key == check)
            .map_or(self.graph.stages.len(), |i| i + 1);
        self.graph.stages.insert(at, fix);
        let edge = Edge {
            kind: self.between(FIX, check),
            ..Edge::new(FIX, check)
        };
        self.graph.edges.push(edge);
        self.back(checks, FIX)
    }

    /// The graph, every template filled in.
    fn done(mut self) -> Graph {
        self.graph.fill_templates();
        for i in 0..self.graph.stages.len() {
            if self.graph.stages[i].open {
                let key = self.graph.stages[i].key.clone();
                let text = edge::default_template(&self.graph, TemplateKind::Open, &key, "");
                self.graph.stages[i].open_template = text;
            }
        }
        self.graph
    }
}

/// An Open stage: its agent may ask anyone on the task.
fn open(mut stage: Stage) -> Stage {
    stage.open = true;
    stage
}

/// A stage you may skip; a failure still counts.
fn optional(mut stage: Stage) -> Stage {
    stage.optional = true;
    stage
}

/// Adds what earlier stages said to what `stage` receives from the one before it.
fn hears(mut stage: Stage, from: &[&str]) -> Stage {
    stage.inputs = from.iter().map(|s| (*s).to_owned()).collect();
    stage
}

fn passes(mut stage: Stage, key: &str, about: &str) -> Stage {
    stage.passes = Some(vec![Output {
        key: key.to_owned(),
        about: about.to_owned(),
        required: false,
    }]);
    stage
}

fn told(mut stage: Stage, instructions: &str) -> Stage {
    instructions.clone_into(&mut stage.instructions);
    stage
}

fn analyze() -> Stage {
    Stage::new("analyze", "Analyze", StageType::Analyze)
}

fn plan() -> Stage {
    Stage::new("plan", "Plan", StageType::Plan)
}

fn build() -> Stage {
    Stage::new("build", "Build", StageType::Build)
}

fn test() -> Stage {
    Stage::new("test", "Test", StageType::Test)
}

fn review() -> Stage {
    Stage::new("review", "Review", StageType::Review)
}

fn validate() -> Stage {
    Stage::new("validate", "Validate", StageType::Validate)
}

fn write_tests() -> Stage {
    Stage::new("generate_tests", "Write Tests", StageType::GenerateTests)
}

fn reproduce() -> Stage {
    Stage::new("reproduce", "Reproduce", StageType::Custom)
}

/// Analyze and Plan by the Lead, in one session.
fn planning() -> Node {
    group("planning", "Planning", LEAD, [analyze(), plan()])
}

/// Analyze and Build by the Developer, in one session.
fn development() -> Node {
    group(
        "development",
        "Development",
        DEVELOPER,
        [analyze(), build()],
    )
}

/// Standard Development.
fn standard(p: Profile) -> Graph {
    match p {
        Profile::Economy => draw(p, vec![development(), one(REVIEWER, review())], &[HAND])
            .fix(&["review"], "review"),
        Profile::Balanced => draw(
            p,
            vec![
                planning(),
                one(DEVELOPER, build()),
                one(TESTER, test()),
                one(REVIEWER, review()),
                one(TESTER, validate()),
            ],
            &[HAND, ASK, HAND, HAND],
        )
        .back(&["test", "review", "validate"], "build"),
        Profile::Performance => return thorough(),
    }
    .done()
}

/// The Performance graph of Standard Development and Generic.
fn thorough() -> Graph {
    draw(
        Profile::Performance,
        vec![
            planning(),
            one(DEVELOPER, build()),
            one(TESTER, test()),
            one(REVIEWER, open(review())),
            one(LEAD, validate()),
        ],
        &[ASK, ASK, HAND, HAND],
    )
    .back(&["test", "review", "validate"], "build")
    .done()
}

/// Tests first.
fn tdd(p: Profile) -> Graph {
    match p {
        Profile::Economy => draw(
            p,
            vec![
                group(
                    "development",
                    "Development",
                    DEVELOPER,
                    [write_tests(), build()],
                ),
                one(TESTER, test()),
            ],
            &[HAND],
        )
        .fix(&["test"], "test"),
        Profile::Balanced => draw(
            p,
            vec![
                one(LEAD, analyze()),
                one(TESTER, write_tests()),
                one(DEVELOPER, hears(build(), &["analyze"])),
                one(TESTER, test()),
                one(REVIEWER, review()),
            ],
            &[HAND, ASK, ASK, HAND],
        )
        .fix(&["test", "review"], "test"),
        Profile::Performance => draw(
            p,
            vec![
                planning(),
                one(TESTER, write_tests()),
                one(DEVELOPER, hears(build(), &["analyze", "plan"])),
                one(TESTER, test()),
                one(REVIEWER, open(review())),
                one(LEAD, validate()),
            ],
            &[ASK, ASK, ASK, HAND, HAND],
        )
        .fix(&["test", "review", "validate"], "test"),
    }
    .done()
}

/// Reproduce the bug, pin it with a test, fix it.
fn bug_fix(p: Profile) -> Graph {
    let bug = || Stage::new("analyze", "Analyze Bug", StageType::Analyze);
    let reproduction = |role| {
        let regression = Stage::new(
            "regression_test",
            "Regression Test",
            StageType::GenerateTests,
        );
        group(
            "reproduction",
            "Reproduction",
            role,
            [reproduce(), regression],
        )
    };
    let fix = || Stage::new(FIX, "Fix", StageType::Fix);
    match p {
        Profile::Economy => draw(
            p,
            vec![
                reproduction(DEVELOPER),
                one(DEVELOPER, fix()),
                one(TESTER, test()),
            ],
            &[HAND, HAND],
        )
        .back(&["test"], FIX),
        Profile::Balanced => draw(
            p,
            vec![
                one(LEAD, bug()),
                reproduction(TESTER),
                one(DEVELOPER, fix()),
                one(TESTER, test()),
                one(REVIEWER, optional(review())),
            ],
            &[HAND, ASK, ASK, HAND],
        )
        .back(&["test", "review"], FIX),
        Profile::Performance => draw(
            p,
            vec![
                one(LEAD, bug()),
                reproduction(TESTER),
                one(DEVELOPER, fix()),
                one(TESTER, test()),
                one(REVIEWER, open(review())),
                one(LEAD, validate()),
            ],
            &[ASK, ASK, ASK, HAND, HAND],
        )
        .back(&["test", "review", "validate"], FIX),
    }
    .done()
}

/// Find the cause before fixing it; a failed check investigates again.
fn debug(p: Profile) -> Graph {
    let investigate = || Stage::new("investigate", "Investigate", StageType::Custom);
    let fix = || Stage::new(FIX, "Fix", StageType::Fix);
    let repair = "repair";
    match p {
        Profile::Economy => draw(
            p,
            vec![
                group(
                    repair,
                    "Repair",
                    DEVELOPER,
                    [reproduce(), investigate(), fix()],
                ),
                one(TESTER, validate()),
            ],
            &[HAND],
        )
        .back(&["validate"], repair),
        Profile::Balanced => draw(
            p,
            vec![
                one(LEAD, analyze()),
                one(TESTER, reproduce()),
                group(repair, "Repair", DEVELOPER, [investigate(), fix()]),
                one(TESTER, validate()),
            ],
            &[HAND, ASK, ASK],
        )
        .back(&["validate"], repair),
        Profile::Performance => draw(
            p,
            vec![
                one(LEAD, analyze()),
                one(TESTER, reproduce()),
                group(repair, "Repair", DEVELOPER, [open(investigate()), fix()]),
                one(TESTER, test()),
                one(REVIEWER, open(review())),
                one(LEAD, validate()),
            ],
            &[ASK, ASK, ASK, HAND, HAND],
        )
        .back(&["test", "review", "validate"], repair),
    }
    .done()
}

/// Restructure without changing behaviour.
fn refactor(p: Profile) -> Graph {
    match p {
        Profile::Economy => {
            draw(p, vec![development(), one(TESTER, test())], &[HAND]).fix(&["test"], "test")
        }
        Profile::Balanced => draw(
            p,
            vec![
                planning(),
                one(DEVELOPER, build()),
                one(TESTER, test()),
                one(REVIEWER, review()),
            ],
            &[HAND, ASK, HAND],
        )
        .back(&["test", "review"], "build"),
        Profile::Performance => {
            let pin = told(
                passes(
                    Stage::new("pin_behaviour", "Pin Behaviour", StageType::Custom),
                    "tests",
                    "Tests and how to run them",
                ),
                "Write tests that pass now and pin what the code does today, so the refactoring \
                 can't change it unnoticed. Commit them. Don't change the code they cover.",
            );
            draw(
                p,
                vec![
                    planning(),
                    one(TESTER, pin),
                    one(DEVELOPER, hears(build(), &["analyze", "plan"])),
                    one(TESTER, test()),
                    one(REVIEWER, open(review())),
                ],
                &[ASK, ASK, ASK, HAND],
            )
            .back(&["test", "review"], "build")
        }
    }
    .done()
}

/// Review a change someone else made. What is wrong with it is the result, so no stage fails
/// over it and nothing goes back.
fn pr_review(p: Profile) -> Graph {
    let changes = || Stage::new("analyze", "Analyze Changes", StageType::Analyze);
    let read = |key: &str, name: &str, more: &str| {
        told(
            passes(
                Stage::new(key, name, StageType::Custom),
                "notes",
                "Each point, with its file and line",
            ),
            &format!(
                "Review the change's diff: correctness, edge cases, security and tests. Don't \
                 change code. What is wrong with it is your result: pass it on, and don't fail \
                 the stage over it.{more}"
            ),
        )
    };
    let code = || read("review", "Review Code", "");
    let checks = || {
        let mut stage = optional(Stage::new("checks", "Run Checks", StageType::Test));
        // What fails is part of the feedback.
        stage.on_failure = FailureAction::Skip;
        stage
    };
    let feedback = |from: &[&str]| {
        told(
            hears(
                Stage::new("feedback", "Write Feedback", StageType::Custom),
                from,
            ),
            "Write the review as its author should read it: what must change, what could, and \
             what is good, each with its file and line. Don't change code.",
        )
    };
    let approval = || {
        let mut stage = optional(Stage::new(
            "approval",
            "Human Approval",
            StageType::HumanApproval,
        ));
        stage.mode = ExecutionMode::Manual;
        stage.on_failure = FailureAction::Skip;
        Node {
            group: None,
            role: None,
            stages: vec![stage],
        }
    };
    let reviewing = |stages: Vec<Stage>| group("reviewing", "Reviewing", REVIEWER, stages);
    match p {
        Profile::Economy => draw(
            p,
            vec![
                reviewing(vec![changes(), code(), feedback(&[])]),
                approval(),
            ],
            &[HAND],
        ),
        Profile::Balanced => draw(
            p,
            vec![
                reviewing(vec![changes(), code()]),
                one(TESTER, checks()),
                one(REVIEWER, feedback(&["review"])),
                approval(),
            ],
            &[HAND, HAND, HAND],
        ),
        Profile::Performance => {
            let second = hears(
                open(read(
                    "second_review",
                    "Second Review",
                    " Look for what the first review missed, and say where you disagree with it.",
                )),
                &["review"],
            );
            draw(
                p,
                vec![
                    reviewing(vec![changes(), code()]),
                    one(TESTER, checks()),
                    one(LEAD, second),
                    one(REVIEWER, feedback(&["review", "checks"])),
                    approval(),
                ],
                &[ASK, HAND, HAND, HAND],
            )
        }
    }
    .done()
}

/// Small changes.
fn quick(p: Profile) -> Graph {
    match p {
        Profile::Economy => draw(
            p,
            vec![one(DEVELOPER, build()), one(TESTER, validate())],
            &[HAND],
        )
        .back(&["validate"], "build"),
        Profile::Balanced => draw(p, vec![development(), one(TESTER, validate())], &[ASK])
            .fix(&["validate"], "validate"),
        Profile::Performance => draw(
            p,
            vec![
                development(),
                one(REVIEWER, open(review())),
                one(TESTER, validate()),
            ],
            &[HAND, HAND],
        )
        .fix(&["review", "validate"], "review"),
    }
    .done()
}

/// Whatever has no workflow of its own.
fn generic(p: Profile) -> Graph {
    match p {
        Profile::Economy => draw(p, vec![development(), one(TESTER, validate())], &[HAND])
            .fix(&["validate"], "validate"),
        Profile::Balanced => {
            let checks = "checking";
            draw(
                p,
                vec![
                    one(LEAD, analyze()),
                    one(DEVELOPER, build()),
                    group(checks, "Checking", TESTER, [test(), validate()]),
                ],
                &[HAND, ASK],
            )
            .back(&[checks], "build")
        }
        Profile::Performance => return thorough(),
    }
    .done()
}

/// Implement, Test, Review, Verify; a failed test or review goes to Fix, then back to Test.
fn legacy(_: Profile) -> Graph {
    let mut drawing = draw(
        Profile::Balanced,
        vec![
            one(
                DEVELOPER,
                Stage::new("implement", "Implement", StageType::Build),
            ),
            one(TESTER, test()),
            one(REVIEWER, review()),
            one(TESTER, Stage::new("verify", "Verify", StageType::Validate)),
        ],
        &[ASK, ASK, ASK],
    )
    .fix(&["test", "review"], "test");
    for edge in &mut drawing.graph.edges {
        // As it always was: the limit is on the fixes.
        if edge.on == Condition::Fail {
            edge.max_tries = None;
        } else if edge.from == FIX {
            edge.max_tries = Some(3);
        }
    }
    drawing.done()
}
