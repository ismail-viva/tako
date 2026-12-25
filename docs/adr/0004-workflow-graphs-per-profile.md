# 4. Workflows are three graphs, one per profile, with explicit edges

Date: 2026-12-25

## Status

Accepted. Replaces the graph format, the transitions and the handoffs of [ADR 3](0003-workflow-engine.md); the rest of that decision stands.

## Context

A workflow was a list of stages with transitions, "run together" groups and handoff templates on top. The next stage was partly the list order and partly a rule, so what the builder showed and what ran could differ. Every task paid for the same number of agents, whatever its size. Any agent could message any other, and a handoff was optional, so an agent could start with nothing. Roles and stage types were fixed lists in code.

Ismail agreed the rules in "Tako workflow review" and approved the drawings of the built-in workflows on 2026-12-25.

## Decision

- **Three graphs:** a workflow document (`WorkflowDoc`, format 2) holds a Balanced graph and optional Economy and Performance ones; a missing one is the same as Balanced. The task's profile (its own, its project's, the global setting) picks the graph and each agent's model. A run pins the profile, a track its workflow version and a session its model.
- **Explicit edges:** the way through a graph is its edges and nothing else, from `start` to `end`. An edge has a kind (hand-off, collaborate, continue), a condition (pass, fail or a named result), an optional maximum of tries and one template, which publishing requires.
- **Groups:** a group is one role, one agent and one session that does its stages in order, joined by Continue edges. A way back into it starts at its first stage. Work never runs in parallel inside a track; tracks run in parallel.
- **What a stage gets** is its incoming edge's template and nothing more. Tako's own template is short; anything else is asked for.
- **Who may ask whom** is a pure rule on the graph (`tako-core/src/workflow/talk.rs`): the same task, then a reply, an Open stage, a Collaborate edge, two leads, one's own lead. takod enforces it on every message.
- **Roles and stage types are rows** you can add to; a workflow, agent or assignment that names one keeps it from being archived.
- **Old versions are read, never rewritten:** `format1.rs` turns a stored format 1 graph into a Balanced graph when it is read. Saving always writes format 2.
- **Built-in workflows are code** (`templates.rs`). When a drawing changes, the next start publishes it as the definition's next version. Your copies and running tasks keep theirs.

## Consequences

- What the editor draws is what runs: the same graph type, validation and routing are used by the editor, the dry run, publishing and the orchestrator.
- A graph that can't run is refused at publish, with the first problem and where it is.
- A "run together" group with several roles in an old workflow becomes stages one after the other, each with the group's ways out; with one role it becomes a group.
- The built-in workflows' approved drawings are kept as text in `tako-core/src/workflow/testdata/built_in.txt`, and a test compares them, so a change to a built-in is a deliberate one.
- Roles and stage types can't be un-archived yet and aren't in the settings export.
