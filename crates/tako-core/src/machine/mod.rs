//! State machines for the task lifecycle, agent session, message delivery and approval
//! statuses.
//!
//! Every status change in Tako goes through one of these tables (from, event, guard, to); a move
//! that is not in a table is rejected with a [`TransitionError`]. The tables follow the
//! multi-workspace plan ([`lifecycle`]) and the data model's session diagram ([`session`]).
//! [`Table::mermaid`] draws a table as a Mermaid state diagram for the docs.
//!
//! Guards are plain facts the caller looked up ([`Guards`]); this module never reads the
//! database or the clock.

use std::fmt;

pub mod approval;
pub mod delivery;
pub mod lifecycle;
pub mod session;

/// Facts a guarded edge may need, looked up by the caller before it asks for a move.
///
/// The default (all false) is the cautious reading: dependencies not done.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Guards {
    /// Every task this one depends on is done.
    pub dependencies_done: bool,
}

impl Guards {
    /// Every combination of the facts, for exhaustive tests.
    #[must_use]
    pub const fn all_combinations() -> [Self; 2] {
        [
            Self {
                dependencies_done: false,
            },
            Self {
                dependencies_done: true,
            },
        ]
    }
}

/// A condition an edge needs before it can be taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Guard {
    /// [`Guards::dependencies_done`] is true.
    DependenciesDone,
}

impl Guard {
    /// Whether this guard holds for `guards`.
    #[must_use]
    pub const fn holds(self, guards: &Guards) -> bool {
        match self {
            Self::DependenciesDone => guards.dependencies_done,
        }
    }

    /// Plain words for diagrams and errors.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DependenciesDone => "dependencies done",
        }
    }
}

impl fmt::Display for Guard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Where an edge comes from in the data model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Basis {
    /// Stated in the data model's workflow text or session diagram.
    Doc,
    /// Not stated in the data model; decided with Ismail on 2026-12-13 so no status is a dead
    /// end (PROGRESS.md, Decisions).
    Decided,
}

/// One allowed move: from `from` on `event`, if `guard` holds, to `to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edge<S: 'static, E: 'static> {
    /// The status the move starts from.
    pub from: S,
    /// What happened.
    pub event: E,
    /// The condition the move needs, if any.
    pub guard: Option<Guard>,
    /// The status the move ends in.
    pub to: S,
    /// The edge's words in the diagram (the data model's words where it has them).
    pub label: &'static str,
    /// Whether the data model states this edge.
    pub basis: Basis,
}

/// A status or event that can appear in a table: copyable, comparable and printable.
pub trait Symbol: Copy + Eq + fmt::Debug + fmt::Display + 'static {}
impl<T: Copy + Eq + fmt::Debug + fmt::Display + 'static> Symbol for T {}

/// A transition table for one status column.
#[derive(Debug)]
pub struct Table<S: 'static, E: 'static> {
    /// The machine's name, e.g. `task`.
    pub name: &'static str,
    /// The status a new row starts in.
    pub initial: S,
    /// The words for the initial arrow in the diagram.
    pub initial_label: &'static str,
    /// Statuses with no way out.
    pub terminal: &'static [S],
    /// Every allowed move, in diagram order. Edges with the same `from` and `event` are tried in
    /// order and the first whose guard holds is taken.
    pub edges: &'static [Edge<S, E>],
}

impl<S: Symbol, E: Symbol> Table<S, E> {
    /// The status after `event` in status `from`, or why the move is not allowed.
    ///
    /// # Errors
    ///
    /// [`TransitionError::NoEdge`] when no edge leaves `from` on `event`;
    /// [`TransitionError::GuardFailed`] when edges exist but none of their guards hold.
    pub fn transition(
        &self,
        from: S,
        event: E,
        guards: &Guards,
    ) -> Result<S, TransitionError<S, E>> {
        let mut failed = None;
        for edge in self
            .edges
            .iter()
            .filter(|e| e.from == from && e.event == event)
        {
            match edge.guard {
                Some(guard) if !guard.holds(guards) => {
                    failed.get_or_insert(guard);
                }
                _ => return Ok(edge.to),
            }
        }
        Err(match failed {
            Some(guard) => TransitionError::GuardFailed {
                machine: self.name,
                from,
                event,
                guard,
            },
            None => TransitionError::NoEdge {
                machine: self.name,
                from,
                event,
            },
        })
    }

    /// Whether `status` has no way out.
    #[must_use]
    pub fn is_terminal(&self, status: S) -> bool {
        self.terminal.contains(&status)
    }

    /// The table as a Mermaid state diagram, one line per distinct (from, to, words), in table
    /// order. A guard is added to the words in brackets and an edge not in the data model is
    /// marked "(added)".
    #[must_use]
    pub fn mermaid(&self) -> String {
        let mut out = String::from("stateDiagram-v2\n");
        out.push_str(&format!(
            "    [*] --> {}: {}\n",
            self.initial, self.initial_label
        ));
        let mut seen: Vec<String> = Vec::new();
        for edge in self.edges {
            let mut words = edge.label.to_owned();
            if let Some(guard) = edge.guard {
                words.push_str(&format!(" [{guard}]"));
            }
            if edge.basis == Basis::Decided {
                words.push_str(" (added)");
            }
            let line = format!("    {} --> {}: {words}\n", edge.from, edge.to);
            if !seen.contains(&line) {
                out.push_str(&line);
                seen.push(line);
            }
        }
        for status in self.terminal {
            out.push_str(&format!("    {status} --> [*]\n"));
        }
        out
    }
}

/// A move that a table does not allow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionError<S, E> {
    /// No edge leaves `from` on `event`.
    NoEdge {
        /// The machine's name, e.g. `task`.
        machine: &'static str,
        /// The current status.
        from: S,
        /// The event that has no edge.
        event: E,
    },
    /// Edges leave `from` on `event`, but none of their guards hold.
    GuardFailed {
        /// The machine's name, e.g. `task`.
        machine: &'static str,
        /// The current status.
        from: S,
        /// The event that was refused.
        event: E,
        /// The first guard that did not hold.
        guard: Guard,
    },
}

impl<S: fmt::Display, E: fmt::Display> fmt::Display for TransitionError<S, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoEdge {
                machine,
                from,
                event,
            } => {
                write!(f, "{machine} cannot move from {from} on {event}")
            }
            Self::GuardFailed {
                machine,
                from,
                event,
                guard,
            } => write!(
                f,
                "{machine} cannot move from {from} on {event}: needs {guard}"
            ),
        }
    }
}

impl<S: fmt::Debug + fmt::Display, E: fmt::Debug + fmt::Display> std::error::Error
    for TransitionError<S, E>
{
}

/// Defines an event enum with `ALL`, `as_str` and `Display`.
macro_rules! events {
    (
        $(#[$meta:meta])*
        $name:ident {
            $($(#[$vmeta:meta])* $variant:ident => $value:literal),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $name {
            $($(#[$vmeta])* $variant,)+
        }

        impl $name {
            /// Every event, in table order.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// The event's name, for logs and activity entries.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $value,)+
                }
            }
        }

        impl ::std::fmt::Display for $name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}
pub(crate) use events;
