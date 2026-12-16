use frigo_core::db::todos::{self, NewTodo, Record};
use frigo_core::model::{Chat, Jid, Message, Origin};
use frigo_core::todo_sync::{self, GROUP_NAME, HEADER};
use frigo_core::wa::WaEvent;
use frigo_core::{sync, unix_now};

use crate::testing::{TestApp, text};

const ME: &str = "me@s.whatsapp.net";
/// The group the fake creates.
const GROUP: &str = "100@g.us";

fn settings(app: &TestApp, here: bool) {
    app.agent
        .set_settings(crate::Settings {
            enabled: true,
            here,
            ..Default::default()
        })
        .unwrap();
}

fn add(app: &TestApp, text: &str) {
    let me = Jid(ME.into());
    let new = NewTodo {
        text,
        category: "everyday",
        due: None,
        source_chat: &me,
        source_id: text,
    };
    todos::add(&app.conn(), &new, unix_now()).unwrap();
}

/// The group as the other PC knows it: it came from WhatsApp.
fn known_group(app: &TestApp) {
    let chat = Chat {
        jid: Jid(GROUP.into()),
        name: GROUP_NAME.into(),
        is_group: true,
        unread: 0,
        last_ts: 0,
        last_preview: String::new(),
        muted: true,
        pinned: false,
        archived: true,
        left: false,
    };
    sync::apply(&app.conn(), WaEvent::ChatUpsert(chat), None).unwrap();
}

/// A message the other PC posted in the group.
fn posted(app: &TestApp, id: &str, words: &str) {
    let message = Message {
        from_me: true,
        sender: Jid(ME.into()),
        origin: Some(Origin::Other),
        ..text(id, GROUP, words, unix_now())
    };
    sync::apply(&app.conn(), WaEvent::Message(message), None).unwrap();
}

fn record(uid: &str, words: &str) -> Record {
    Record {
        uid: uid.into(),
        text: words.into(),
        category: "everyday".into(),
        due: None,
        state: "open".into(),
        evidence: None,
        source_chat: ME.into(),
        source_id: format!("m-{uid}"),
        created: 1,
        changed: 2,
    }
}

fn sent(app: &TestApp) -> Vec<String> {
    let sent = app.fake.sent.lock().unwrap();
    sent.iter()
        .map(|(chat, text)| format!("{} {text}", chat.0))
        .collect()
}

#[tokio::test]
async fn the_main_pc_makes_the_group_and_posts_its_to_dos() {
    let app = TestApp::new(vec![]);
    settings(&app, true);
    add(&app, "buy milk");
    assert!(!app.agent.sync_todos().await.unwrap());
    let sent = sent(&app);
    assert_eq!(sent[0], format!("{GROUP} created group {GROUP_NAME}"));
    assert!(
        sent.contains(&format!("{GROUP} {}", todo_sync::resend())),
        "{sent:?}"
    );
    let posts: Vec<_> = sent.iter().filter(|s| s.contains("buy milk")).collect();
    assert_eq!(posts.len(), 1, "{sent:?}");
    assert!(posts[0].starts_with(&format!("{GROUP} {HEADER}")));
    assert!(todos::unposted(&app.conn()).unwrap().is_empty());
    // Hidden in FrigoChat; archived and muted on the phone.
    assert!(app.agent.runtime.chats().unwrap().iter().all(|c| c.jid.0 != GROUP));
    let all = frigo_core::db::chats::list(&app.conn()).unwrap();
    let chat = all.into_iter().find(|c| c.jid.0 == GROUP).unwrap();
    assert!(chat.archived && chat.muted);

    app.agent.sync_todos().await.unwrap();
    assert_eq!(
        app.fake.sent.lock().unwrap().len(),
        sent.len(),
        "nothing new to post"
    );
}

#[tokio::test]
async fn the_other_pc_takes_the_to_dos_from_the_group() {
    let app = TestApp::new(vec![]);
    settings(&app, false);
    known_group(&app);
    posted(
        &app,
        "p1",
        &todo_sync::encode(&[record("aa", "call the plumber")])[0],
    );
    assert!(app.agent.sync_todos().await.unwrap());
    let listed = todos::listed(&app.conn()).unwrap();
    assert_eq!(listed[0].text, "call the plumber");
    // Only the ask for everything; nothing created, nothing posted back.
    assert_eq!(sent(&app), [format!("{GROUP} {}", todo_sync::resend())]);
    assert!(!app.agent.sync_todos().await.unwrap(), "read once");
}

#[tokio::test]
async fn asked_for_everything_it_posts_everything_again() {
    let app = TestApp::new(vec![]);
    settings(&app, true);
    add(&app, "buy milk");
    app.agent.sync_todos().await.unwrap();
    posted(&app, "p1", &todo_sync::resend());
    app.agent.sync_todos().await.unwrap();
    let posts = sent(&app)
        .into_iter()
        .filter(|s| s.contains("buy milk"))
        .count();
    assert_eq!(posts, 2);
}

#[tokio::test]
async fn without_a_group_the_other_pc_waits() {
    let app = TestApp::new(vec![]);
    settings(&app, false);
    add(&app, "buy milk");
    assert!(!app.agent.sync_todos().await.unwrap());
    assert!(sent(&app).is_empty());
    assert_eq!(todos::unposted(&app.conn()).unwrap().len(), 1);
}
