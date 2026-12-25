//! Small workflows for the tests of the stage executor and the scheduler: stages in order, with
//! branches, loops, groups and templates on top. `graphs.rs` draws its graphs edge by edge.

use tako_core::workflow::handoff::START;
use tako_core::workflow::{
    Condition, END, Edge, EdgeKind, Graph, Group, Stage, StageType, WorkflowDoc,
};

/// Stages that run in order; each goes on to the next on pass unless `moves` says otherwise.
#[derive(Clone)]
pub(super) struct Flow {
    pub(super) stages: Vec<Stage>,
    /// Branches and loops.
    pub(super) moves: Vec<Edge>,
    /// Groups, each of stages next to each other. Their stages need no role of their own.
    pub(super) groups: Vec<Group>,
    /// Your own templates: from, to, text.
    pub(super) templates: Vec<(&'static str, &'static str, &'static str)>,
}

impl Flow {
    pub(super) fn sequential(stages: Vec<Stage>) -> Self {
        Self {
            stages,
            moves: Vec::new(),
            groups: Vec::new(),
            templates: Vec::new(),
        }
    }

    /// The graph: a stage without a role is the lead's, and stages next to each other may ask
    /// each other.
    fn graph(&self) -> Graph {
        let mut stages = self.stages.clone();
        let mut edges = Vec::new();
        let mut nodes: Vec<&str> = Vec::new();
        for stage in &mut stages {
            if self.groups.iter().any(|g| g.stages.contains(&stage.key)) {
                stage.role = None;
            } else if stage.role.is_none() && stage.stage_type != StageType::HumanApproval {
                stage.role = Some("lead".into());
            }
        }
        for stage in &self.stages {
            let group = self.groups.iter().find(|g| g.stages.contains(&stage.key));
            let node = group.map_or(stage.key.as_str(), |g| g.key.as_str());
            if !nodes.contains(&node) {
                nodes.push(node);
            }
        }
        for group in &self.groups {
            edges.extend(group.stages.windows(2).map(|pair| Edge {
                kind: EdgeKind::Continue,
                ..Edge::new(&pair[0], &pair[1])
            }));
        }
        edges.push(Edge::new(START, nodes[0]));
        for (i, node) in nodes.iter().enumerate() {
            let own: Vec<&Edge> = self.moves.iter().filter(|e| e.from == *node).collect();
            if !own.iter().any(|e| e.on == Condition::Pass) {
                edges.push(t(
                    node,
                    Condition::Pass,
                    nodes.get(i + 1).copied().unwrap_or(END),
                    None,
                ));
            }
            edges.extend(own.into_iter().cloned());
        }
        for (from, to, text) in &self.templates {
            for edge in edges.iter_mut().filter(|e| e.from == *from && e.to == *to) {
                edge.template = (*text).to_owned();
            }
        }
        let mut graph = Graph {
            stages,
            groups: self.groups.clone(),
            edges,
        };
        graph.fill_templates();
        graph
    }

    /// The stored JSON of a workflow with this graph, checked to have no problems.
    pub(super) fn json(&self) -> String {
        let doc = WorkflowDoc::new(self.graph());
        assert_eq!(doc.validate(), Ok(()));
        doc.to_json().unwrap()
    }
}

/// A move.
pub(super) fn t(from: &str, on: Condition, to: &str, max: Option<u32>) -> Edge {
    Edge {
        kind: if to == END {
            EdgeKind::HandOff
        } else {
            EdgeKind::Collaborate
        },
        on,
        max_tries: max,
        ..Edge::new(from, to)
    }
}

/// Analyze, Plan, Build, Test, Review and Validate, each on its own; a failed Test or Review
/// goes back to Build.
pub(super) fn six_stages() -> Flow {
    let stage = |key: &str, name: &str, ty, role: &str| {
        let mut s = Stage::new(key, name, ty);
        s.role = Some(role.into());
        s
    };
    let mut build = stage("build", "Build", StageType::Build, "developer");
    build.inputs = vec!["analyze".into(), "plan".into()];
    let mut flow = Flow::sequential(vec![
        stage("analyze", "Analyze", StageType::Analyze, "planner"),
        stage("plan", "Plan", StageType::Plan, "planner"),
        build,
        stage("test", "Test", StageType::Test, "tester"),
        stage("review", "Review", StageType::Review, "reviewer"),
        stage("validate", "Validate", StageType::Validate, "tester"),
    ]);
    flow.moves = vec![
        t("test", Condition::Fail, "build", Some(3)),
        t("review", Condition::Fail, "build", Some(3)),
    ];
    flow
}
