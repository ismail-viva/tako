//! Assignment ranking (step 5.2): which agents the planner's work goes to, as the data model's
//! "Planning and assignment" text says. The project's role defaults come first, in their sort
//! order; then agents whose standing role fits; agents at `max_concurrent_sessions` are skipped;
//! the rest are ranked by capability match, then workload (live sessions), then rank (lower is
//! more senior). Pure: the caller loads agents, role defaults and session counts.

use std::cmp::Reverse;
use std::collections::BTreeSet;

use crate::ids::AgentId;
use crate::status::{AgentRole, AgentStatus};

/// One agent as the ranking sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// The agent.
    pub agent: AgentId,
    /// Its standing role.
    pub role: AgentRole,
    /// Whether it takes work.
    pub status: AgentStatus,
    /// Lower is more senior.
    pub rank: i64,
    /// Its capabilities, as configured (`capabilities_json`).
    pub capabilities: Vec<String>,
    /// Live sessions it runs now, across tasks.
    pub live_sessions: u32,
    /// `max_concurrent_sessions`.
    pub max_sessions: u32,
    /// Its place in the project's role defaults for the wanted role and workspace (lowest
    /// first), or `None` when it isn't one.
    pub default_sort: Option<i64>,
}

impl Candidate {
    /// Whether it can take one more session.
    #[must_use]
    pub const fn has_room(&self) -> bool {
        self.live_sessions < self.max_sessions
    }
}

/// One agent the ranking would pick, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ranked {
    /// The agent.
    pub agent: AgentId,
    /// Whether it came from the role defaults.
    pub default: bool,
    /// How many of its capabilities the work mentions.
    pub matches: usize,
}

/// The words of `text`, lower case: letters, digits, `+` and `#`, so `C++` and `C#` survive.
#[must_use]
pub fn words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '+' || c == '#'))
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// How many of `capabilities` appear in `words` (case ignored).
#[must_use]
pub fn matches(capabilities: &[String], words: &BTreeSet<String>) -> usize {
    capabilities
        .iter()
        .filter(|c| words.contains(&c.trim().to_lowercase()))
        .count()
}

/// The candidates for `role`, best first. `role: None` (a lead) takes role defaults only.
/// Inactive agents and agents with no room are left out.
#[must_use]
pub fn rank(
    candidates: &[Candidate],
    role: Option<AgentRole>,
    work: &BTreeSet<String>,
) -> Vec<Ranked> {
    let mut picked: Vec<(usize, &Candidate, usize)> = candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| c.status == AgentStatus::Active && c.has_room())
        .filter(|(_, c)| c.default_sort.is_some() || role.is_some_and(|r| r == c.role))
        .map(|(i, c)| (i, c, matches(&c.capabilities, work)))
        .collect();
    picked.sort_by_key(|&(i, c, m)| {
        (
            c.default_sort.is_none(),
            c.default_sort,
            Reverse(m),
            c.live_sessions,
            c.rank,
            i,
        )
    });
    picked
        .into_iter()
        .map(|(_, c, m)| Ranked {
            agent: c.agent,
            default: c.default_sort.is_some(),
            matches: m,
        })
        .collect()
}

/// The lead among the agents assigned to a task workspace: the most senior (lowest rank),
/// the first on a tie.
#[must_use]
pub fn senior(assigned: &[(AgentId, i64)]) -> Option<AgentId> {
    assigned
        .iter()
        .enumerate()
        .min_by_key(|&(i, &(_, rank))| (rank, i))
        .map(|(_, &(a, _))| a)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use proptest::prelude::*;

    use super::*;

    fn id(n: u128) -> AgentId {
        AgentId::from_parts(crate::UnixMs::from_millis(1), n)
    }

    fn agent(n: u128, role: AgentRole, rank: i64, caps: &[&str]) -> Candidate {
        Candidate {
            agent: id(n),
            role,
            status: AgentStatus::Active,
            rank,
            capabilities: caps.iter().map(|&c| c.to_owned()).collect(),
            live_sessions: 0,
            max_sessions: 3,
            default_sort: None,
        }
    }

    fn order(r: &[Ranked]) -> Vec<u128> {
        r.iter().map(|x| x.agent.as_ulid().random()).collect()
    }

    #[test]
    fn ranking_table() {
        use AgentRole::{Developer as D, Tester as T};
        let work = words("Backend: Rust and SQL, plus C++ bindings");
        type Case = (&'static str, Vec<Candidate>, Option<AgentRole>, Vec<u128>);
        let busy = |mut c: Candidate, live| {
            c.live_sessions = live;
            c
        };
        let default = |mut c: Candidate, sort| {
            c.default_sort = Some(sort);
            c
        };
        let off = |mut c: Candidate| {
            c.status = AgentStatus::Inactive;
            c
        };
        let cases: Vec<Case> = vec![
            (
                "role filters, capability match wins",
                vec![
                    agent(1, D, 1, &["go"]),
                    agent(2, T, 1, &["rust"]),
                    agent(3, D, 5, &["Rust", "sql"]),
                ],
                Some(D),
                vec![3, 1],
            ),
            (
                "same match: lighter workload wins, then rank",
                vec![
                    busy(agent(1, D, 1, &[]), 2),
                    agent(2, D, 9, &[]),
                    agent(3, D, 4, &[]),
                ],
                Some(D),
                vec![3, 2, 1],
            ),
            (
                "role defaults first, in sort order, whatever their role",
                vec![
                    agent(1, D, 1, &["rust", "sql"]),
                    default(agent(2, T, 9, &[]), 2),
                    default(agent(3, D, 9, &[]), 1),
                ],
                Some(D),
                vec![3, 2, 1],
            ),
            (
                "agents at max_concurrent_sessions and inactive ones are skipped",
                vec![
                    busy(agent(1, D, 1, &[]), 3),
                    default(busy(agent(2, D, 1, &[]), 3), 0),
                    off(agent(3, D, 1, &[])),
                    agent(4, D, 9, &[]),
                ],
                Some(D),
                vec![4],
            ),
            (
                "a lead comes from role defaults only",
                vec![agent(1, D, 0, &[]), default(agent(2, D, 5, &[]), 0)],
                None,
                vec![2],
            ),
            ("nobody fits", vec![agent(1, T, 1, &[])], Some(D), vec![]),
            (
                "full tie keeps input order",
                vec![agent(7, D, 1, &[]), agent(5, D, 1, &[])],
                Some(D),
                vec![7, 5],
            ),
        ];
        for (name, candidates, role, want) in cases {
            assert_eq!(order(&rank(&candidates, role, &work)), want, "{name}");
        }
    }

    #[test]
    fn words_and_matches() {
        let w = words("Fix the C++ parser; add SQL tests");
        assert!(w.contains("c++") && w.contains("sql") && w.contains("tests"));
        assert_eq!(
            matches(&["SQL".into(), " tests ".into(), "go".into()], &w),
            2
        );
    }

    #[test]
    fn senior_is_lowest_rank_then_first() {
        assert_eq!(senior(&[]), None);
        assert_eq!(senior(&[(id(1), 3), (id(2), 1), (id(3), 1)]), Some(id(2)));
    }

    proptest! {
        /// Picking the best candidate again and again, counting each pick as a new live
        /// session, never takes an agent past max_concurrent_sessions, and stops only when
        /// every active agent of the role is full.
        #[test]
        fn no_agent_exceeds_max_concurrent_sessions(
            agents in prop::collection::vec((0u32..4, 1u32..4, 0i64..5, any::<bool>(), prop::option::of(0i64..3)), 1..8),
            picks in 0usize..40,
        ) {
            let mut cands: Vec<Candidate> = agents
                .iter()
                .enumerate()
                .map(|(i, &(live, max, rank, dev, sort))| Candidate {
                    agent: id(i as u128 + 1),
                    role: if dev { AgentRole::Developer } else { AgentRole::Tester },
                    status: AgentStatus::Active,
                    rank,
                    capabilities: Vec::new(),
                    live_sessions: live.min(max),
                    max_sessions: max,
                    default_sort: sort,
                })
                .collect();
            let work = BTreeSet::new();
            for _ in 0..picks {
                let Some(best) = rank(&cands, Some(AgentRole::Developer), &work).first().copied() else {
                    let open = cands.iter().any(|c| c.has_room()
                        && (c.default_sort.is_some() || c.role == AgentRole::Developer));
                    prop_assert!(!open, "a candidate had room but none was picked");
                    break;
                };
                let c = cands.iter_mut().find(|c| c.agent == best.agent).unwrap();
                c.live_sessions += 1;
            }
            for c in &cands {
                prop_assert!(c.live_sessions <= c.max_sessions);
            }
        }
    }
}
