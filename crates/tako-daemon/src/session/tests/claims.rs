//! Step 4.4: two fake agents in one shared_aware worktree claim paths through the real `tako`
//! CLI. Kai clashes with nova's claim and sees her handle and note; kai's lapsed claim no longer
//! blocks nova; after nova releases, kai's claim goes through. A commit of nova's claimed files
//! sends kai a queued note that kai reads at its idle prompt; a commit nobody claimed sends one
//! from Tako to both. Bad globs (traversal, absolute paths) are refused.

use tako_core::ids::{AssignmentId, TaskWorkspaceId};
use tako_testkit::TempRepo;

use super::identity::{Served, assign, second_agent, served};
use super::*;
use crate::claims::CommitNotes;

const NOVA: &str = r#"
[[step]]
action = "run"
argv = ["TAKO", "claim", "src/export/**", "--note", "csv export"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "claim", "../secrets"]
expect_code = 1
[[step]]
action = "run"
argv = ["TAKO", "claim", "/etc/passwd"]
expect_code = 1
[[step]]
action = "print"
text = "NOVA CLAIMED"
[[step]]
action = "wait_input"
expect = "go"
[[step]]
action = "run"
argv = ["TAKO", "claim", "src/import/a.rs"]
expect_code = 0
[[step]]
action = "print"
text = "NOVA SECOND"
[[step]]
action = "wait_input"
expect = "release"
[[step]]
action = "run"
argv = ["TAKO", "release", "src/export/**"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "release", "src/export/**"]
expect_code = 1
[[step]]
action = "print"
text = "NOVA RELEASED"
[[step]]
action = "wait_input"
"#;

const KAI: &str = r#"
[[step]]
action = "run"
argv = ["TAKO", "claim", "src/import/**", "--for", "5"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "claim", "src/export/csv.rs"]
expect_code = 1
[[step]]
action = "run"
argv = ["TAKO", "claims"]
expect_code = 0
[[step]]
action = "print"
text = "KAI CLAIMED"
[[step]]
action = "wait_input"
expect = "again"
[[step]]
action = "run"
argv = ["TAKO", "claim", "src/export/csv.rs"]
expect_code = 0
[[step]]
action = "print"
text = "KAI AFTER"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
expect = "[tako m1 from nova@SHOP-1.be]"
[[step]]
action = "print"
text = "KAI NOTED"
[[step]]
action = "wait_input"
"#;

impl Served {
    /// Starts `agent`'s session in the shared worktree `dir`.
    fn start_in(
        &self,
        agent: tako_core::ids::AgentId,
        handle: &str,
        (assignment, tw): (AssignmentId, TaskWorkspaceId),
        dir: &str,
        launch: Launch,
    ) -> SessionId {
        let mut new = new_session(&self.live.f);
        new.agent_id = agent;
        new.handle = handle.into();
        (new.cols, new.rows) = (120, 40);
        new.assignment_id = Some(assignment);
        new.task_workspace_id = Some(tw);
        new.worktree_path = dir.into();
        self.registry.start(new, launch).unwrap()
    }

    /// (sender session, recipients) of message `number`.
    fn note(&self, number: i64) -> (Option<String>, Vec<String>) {
        let conn = command::lock(&self.live.db);
        let from: Option<String> = conn
            .query_row(
                "SELECT from_session_id FROM message WHERE rowid = ?1",
                [number],
                |r| r.get(0),
            )
            .unwrap();
        let to = conn
            .prepare(
                "SELECT d.recipient_session_id FROM delivery d JOIN message m ON m.id = d.message_id
                 WHERE m.rowid = ?1 ORDER BY d.recipient_session_id",
            )
            .unwrap()
            .query_map([number], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        (from, to)
    }
}

#[tokio::test]
async fn agents_claim_clash_release_and_hear_of_commits() {
    let s = served();
    let repo = TempRepo::new().unwrap();
    let dir = repo.path().display().to_string();
    let nova_at = assign(&s, s.live.f.agent, "be", "developer", true);
    let kai_id = second_agent(&s, "kai");
    let kai_at = assign(&s, kai_id, "be", "developer", false);
    {
        let conn = command::lock(&s.live.db);
        conn.execute(
            "UPDATE task_workspace SET worktree_mode = 'shared_aware', shared_worktree_path = ?1",
            [&dir],
        )
        .unwrap();
    }

    let nova = s.start_in(
        s.live.f.agent,
        "nova@SHOP-1.be",
        nova_at,
        &dir,
        s.launch(NOVA, false),
    );
    s.screen_has(nova, &["NOVA CLAIMED"]).await;
    let kai = s.start_in(kai_id, "kai@SHOP-1.be", kai_at, &dir, s.launch(KAI, true));
    s.screen_has(
        kai,
        &[
            "src/export/csv.rs overlaps src/export/**, held by nova@SHOP-1.be for 60 more min: csv export",
            "src/import/**  kai@SHOP-1.be  5 min left",
            "KAI CLAIMED",
        ],
    )
    .await;

    // Kai's claim lapses, so it no longer blocks nova.
    {
        let conn = command::lock(&s.live.db);
        conn.execute(
            "UPDATE file_claim SET expires_at = 1 WHERE path_glob = 'src/import/**'",
            [],
        )
        .unwrap();
    }
    s.registry.input(nova, "go\r", false).unwrap();
    s.screen_has(nova, &["src/import/a.rs  nova@SHOP-1.be", "NOVA SECOND"])
        .await;

    // Nova commits files she claimed: kai, the other session there, gets the note.
    let events = bus::new(bus::CAPACITY);
    let mut notes = CommitNotes::default();
    assert_eq!(
        notes.poll(&s.live.db, &events).unwrap(),
        0,
        "starts at HEAD"
    );
    repo.write_file("src/export/csv.rs", "csv\n").unwrap();
    let sha = repo.commit_all("add csv export").unwrap();
    assert_eq!(notes.poll(&s.live.db, &events).unwrap(), 1);
    assert_eq!(
        notes.poll(&s.live.db, &events).unwrap(),
        0,
        "each commit once"
    );
    assert_eq!(s.note(1), (Some(nova.to_string()), vec![kai.to_string()]));
    let body: String = command::lock(&s.live.db)
        .query_row("SELECT body FROM message WHERE rowid = 1", [], |r| r.get(0))
        .unwrap();
    assert!(
        body.starts_with(&format!(
            "commit {} \"add csv export\" changed src/export/csv.rs.",
            &sha[..7]
        )),
        "{body}"
    );

    // Nova releases; kai's claim on her old path now goes through, then the note arrives.
    s.registry.input(nova, "release\r", false).unwrap();
    s.screen_has(
        nova,
        &[
            "released 1",
            "holds no claim on src/export/**",
            "NOVA RELEASED",
        ],
    )
    .await;
    s.registry.input(kai, "again\r", false).unwrap();
    s.screen_has(kai, &["KAI AFTER", "KAI NOTED"]).await;

    // A commit nobody claimed comes from Tako, to both.
    repo.write_file("docs/notes.md", "notes\n").unwrap();
    repo.commit_all("notes").unwrap();
    assert_eq!(notes.poll(&s.live.db, &events).unwrap(), 1);
    let (from, mut to) = s.note(2);
    to.sort();
    let mut both = vec![nova.to_string(), kai.to_string()];
    both.sort();
    assert_eq!((from, to), (None, both));

    let conn = command::lock(&s.live.db);
    let open: Vec<(String, String)> = conn
        .prepare(
            "SELECT s.handle, f.path_glob FROM file_claim f JOIN agent_session s ON s.id = f.session_id
             WHERE f.released_at IS NULL ORDER BY f.created_at",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        open,
        [
            ("kai@SHOP-1.be".into(), "src/import/**".into()),
            ("nova@SHOP-1.be".into(), "src/import/a.rs".into()),
            ("kai@SHOP-1.be".into(), "src/export/csv.rs".into()),
        ],
        "a lapsed claim stays until released; nova's export claim is released"
    );
    let actions: Vec<String> = conn
        .prepare("SELECT action FROM activity_log WHERE action LIKE 'claim.%' ORDER BY seq")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        actions,
        [
            "claim.added",
            "claim.added",
            "claim.added",
            "claim.commit_noted",
            "claim.released",
            "claim.added",
            "claim.commit_noted",
        ]
    );
}

#[tokio::test]
async fn claims_need_a_shared_aware_worktree() {
    let s = served();
    let at = assign(&s, s.live.f.agent, "be", "developer", true);
    let nova = s.start_in(
        s.live.f.agent,
        "nova@SHOP-1.be",
        at,
        "/tmp/wt",
        s.launch(
            r#"
[[step]]
action = "run"
argv = ["TAKO", "claim", "src/**"]
expect_code = 1
[[step]]
action = "run"
argv = ["TAKO", "claims"]
expect_code = 1
[[step]]
action = "print"
text = "OWN DONE"
[[step]]
action = "wait_input"
"#,
            false,
        ),
    );
    s.screen_has(
        nova,
        &[
            "claims are for shared_aware worktrees; nova@SHOP-1.be's worktree is shared",
            "OWN DONE",
        ],
    )
    .await;
}
