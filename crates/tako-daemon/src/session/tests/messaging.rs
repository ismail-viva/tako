//! Step 4.2: two fake agents message each other through the real `tako` CLI. Queued messages
//! to a stopped agent wait, then arrive as one batch (oldest first, urgent ones in place) at
//! its first idle prompt after resume; a question times out (exit 3) while nobody answers; an
//! urgent message interrupts a busy agent; a clear hands queued copies to the next tab; unread
//! urgent copies reach your Inbox.

use tako_core::ids::{DeliveryId, MessageId};
use tako_core::status::{DeliveryState, MessagePriority, MessageTarget};
use tako_db::repo::message::{Delivery, Message};

use super::identity::{Served, assign, second_agent, served};
use super::*;
use crate::messaging::deliver;

const NOVA: &str = r#"
[[step]]
action = "run"
argv = ["TAKO", "send", "@kai", "first"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "send", "kai@SHOP-1.fe", "second", "--urgent"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "send", "@nobody", "hello"]
expect_code = 2
[[step]]
action = "run"
argv = ["TAKO", "ask", "@kai", "ready?", "--wait", "1"]
expect_code = 3
[[step]]
action = "run"
argv = ["TAKO", "send", "@user", "kai is stopped"]
expect_code = 0
[[step]]
action = "print"
text = "NOVA SENT"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
expect = "[tako m5 from kai@SHOP-1.fe]"
[[step]]
action = "wait_input"
expect = "yes"
[[step]]
action = "run"
argv = ["TAKO", "send", "@task", "stop", "--urgent"]
expect_code = 0
[[step]]
action = "print"
text = "NOVA DONE"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
"#;

const KAI_FIRST: &str = r#"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
"#;

const KAI: &str = r#"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
expect = "[tako m1 from nova@SHOP-1.be]"
[[step]]
action = "wait_input"
expect = "first"
[[step]]
action = "wait_input"
expect = ""
[[step]]
action = "wait_input"
expect = "[tako m2 urgent from nova@SHOP-1.be]"
[[step]]
action = "wait_input"
expect = "second"
[[step]]
action = "wait_input"
expect = ""
[[step]]
action = "wait_input"
expect = "[tako m3 from nova@SHOP-1.be]"
[[step]]
action = "wait_input"
expect = "ready?"
[[step]]
action = "run"
argv = ["TAKO", "send", "@user", "hi"]
expect_code = 1
[[step]]
action = "run"
argv = ["TAKO", "inbox", "m3"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "reply", "m3", "yes"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "ack", "m1", "m2"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "ack", "m4"]
expect_code = 1
[[step]]
action = "print"
text = "KAI BUSY"
[[step]]
action = "wait_input"
[[step]]
action = "wait_input"
expect = "stop"
[[step]]
action = "print"
text = "KAI INTERRUPTED"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
"#;

impl Served {
    fn deliveries(&self) -> Vec<(i64, Option<SessionId>, DeliveryState, bool)> {
        let conn = command::lock(&self.live.db);
        let mut stmt = conn
            .prepare(
                "SELECT m.rowid, d.recipient_session_id, d.state, d.read_at IS NOT NULL
                 FROM delivery d JOIN message m ON m.id = d.message_id
                 ORDER BY m.rowid, d.recipient_session_id",
            )
            .unwrap();
        stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<String>>(1)?.map(|s| s.parse().unwrap()),
                r.get::<_, String>(2)?.parse().unwrap(),
                r.get(3)?,
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    }
}

#[tokio::test]
async fn messages_take_their_lanes_across_a_stop_and_a_reply() {
    use DeliveryState::{Delivered, Read};
    let s = served();
    {
        let conn = command::lock(&s.live.db);
        conn.execute(
            "UPDATE agent SET permissions_json = '{\"may_message_user\": true}' WHERE id = ?1",
            [s.live.f.agent.to_string()],
        )
        .unwrap();
    }
    let nova_at = assign(&s, s.live.f.agent, "be", "developer", true);
    let kai_id = second_agent(&s, "kai");
    // Both lead their workspace: that is what lets them talk across workspaces.
    let kai_at = assign(&s, kai_id, "fe", "reviewer", true);

    // Kai's session exists but is stopped: messages to it wait.
    let kai = s.start_as(kai_id, "kai@SHOP-1.fe", kai_at, s.launch(KAI_FIRST, false));
    s.registry.stop(kai).unwrap();
    let nova = s.start_as(
        s.live.f.agent,
        "nova@SHOP-1.be",
        nova_at,
        s.launch(NOVA, true),
    );
    s.screen_has(
        nova,
        &[
            "sent m1 to kai@SHOP-1.fe",
            "unknown handle",
            "no reply to m3",
            "NOVA SENT",
        ],
    )
    .await;
    let queued = s.deliveries();
    assert_eq!(
        queued,
        [
            (1, Some(kai), DeliveryState::Queued, false),
            (2, Some(kai), DeliveryState::Queued, false),
            (3, Some(kai), DeliveryState::Queued, false),
            (4, None, Delivered, false),
        ],
        "nothing reaches a stopped session; @user goes to your Inbox only"
    );

    // Resumed, kai gets all three at its first idle prompt, oldest first, the urgent one in
    // place; it answers m3, and nova's urgent @task message interrupts it while it is busy.
    s.registry
        .relaunch(kai, SessionEvent::Attach, &s.launch(KAI, true))
        .unwrap();
    s.screen_has(
        kai,
        &["KAI INTERRUPTED", "no message m4 for you", "not permitted"],
    )
    .await;
    s.screen_has(nova, &["NOVA DONE"]).await;
    assert_eq!(
        s.deliveries(),
        [
            (1, Some(kai), Read, true),
            (2, Some(kai), Read, true),
            (3, Some(kai), Read, true),
            (4, None, Delivered, false),
            (5, Some(nova), Delivered, false),
            (6, Some(kai), Delivered, false),
        ]
    );

    // m6 is urgent and unread: your Inbox gets it too, once.
    {
        let conn = command::lock(&s.live.db);
        let mut escalate = deliver::Escalate {
            after: Duration::ZERO,
        };
        let timers = escalate.timers(&conn).unwrap();
        assert_eq!(timers.len(), 1);
        let changes = escalate.on_timer(&conn, &timers[0], now()).unwrap();
        assert_eq!(changes[0].action, "message.escalated");
        assert!(escalate.timers(&conn).unwrap().is_empty());
    }
    assert_eq!(s.deliveries().len(), 7);
    s.registry.kill(kai);
    s.registry.kill(nova);
}

#[test]
fn a_clear_hands_queued_copies_to_the_next_tab() {
    let l = live();
    let conn = command::lock(&l.db);
    let old = lifecycle::create(&conn, &new_session(&l.f), now())
        .unwrap()
        .0
        .id;
    let mut tab = new_session(&l.f);
    tab.handle = "nova@SHOP-1.tab2".into();
    let next = lifecycle::create(&conn, &tab, now()).unwrap().0.id;
    let m = repo::insert(
        &conn,
        MessageId::from_parts(now(), random_u128()),
        &Message {
            project_id: l.f.project,
            task_id: None,
            from_session_id: None,
            to_kind: MessageTarget::Agent,
            to_ref: Some("nova".into()),
            priority: MessagePriority::Normal,
            body: "hi".into(),
            reply_to_id: None,
            kind: tako_core::status::MessageKind::Message,
        },
    )
    .unwrap()
    .id;
    let copy = |state| Delivery {
        message_id: m,
        recipient_session_id: Some(old),
        state,
        attempts: 0,
        delivered_at: None,
        read_at: None,
        error: None,
    };
    let queued = repo::insert(
        &conn,
        DeliveryId::from_parts(now(), random_u128()),
        &copy(DeliveryState::Queued),
    )
    .unwrap()
    .id;
    assert_eq!(deliver::follow_clear(&conn, old, next).unwrap(), 1);
    let moved = repo::get::<Delivery>(&conn, queued).unwrap().unwrap().data;
    assert_eq!(moved.recipient_session_id, Some(next));
    assert_eq!(deliver::pending(&conn, next).unwrap().len(), 1);
    assert!(deliver::pending(&conn, old).unwrap().is_empty());
}
