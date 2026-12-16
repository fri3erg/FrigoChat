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

/// The group as the other PC knows it: it came from WhatsApp, with only the user in it.
fn known_group(app: &TestApp) {
    app.fake.alone.lock().unwrap().push(Jid(GROUP.into()));
    someones_group(app);
}

/// A group of the same name that somebody else is in.
fn someones_group(app: &TestApp) {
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
    assert!(
        app.agent
            .runtime
            .chats()
            .unwrap()
            .iter()
            .all(|c| c.jid.0 != GROUP)
    );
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
        &todo_sync::encode(&[record("aaaaaaaaaaaaaaaa", "call the plumber")])[0],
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

#[tokio::test]
async fn a_group_somebody_else_is_in_is_never_used() {
    let app = TestApp::new(vec![]);
    settings(&app, false);
    someones_group(&app);
    posted(
        &app,
        "p1",
        &todo_sync::encode(&[record("aaaaaaaaaaaaaaaa", "call the plumber")])[0],
    );
    add(&app, "buy milk");
    assert!(!app.agent.sync_todos().await.unwrap());
    assert!(sent(&app).is_empty());
    assert_eq!(todos::listed(&app.conn()).unwrap().len(), 1, "only its own");
}

#[tokio::test]
async fn nothing_is_posted_once_somebody_joined() {
    let app = TestApp::new(vec![]);
    settings(&app, true);
    app.agent.sync_todos().await.unwrap();
    app.fake.alone.lock().unwrap().clear();
    add(&app, "buy milk");
    let error = app.agent.sync_todos().await.unwrap_err();
    assert!(error.to_string().contains("somebody else"), "{error}");
    assert!(!sent(&app).iter().any(|s| s.contains("buy milk")));
}

#[tokio::test]
async fn only_to_dos_the_user_posted_and_in_shape_are_taken() {
    let app = TestApp::new(vec![]);
    settings(&app, false);
    known_group(&app);
    let theirs = Message {
        from_me: false,
        sender: Jid("391@s.whatsapp.net".into()),
        ..text(
            "p1",
            GROUP,
            &todo_sync::encode(&[record("aaaaaaaaaaaaaaaa", "from somebody")])[0],
            unix_now(),
        )
    };
    sync::apply(&app.conn(), WaEvent::Message(theirs), None).unwrap();
    let future = Record {
        changed: unix_now() + 7 * 86_400,
        ..record("bbbbbbbbbbbbbbbb", "forever newest")
    };
    let bad_due = Record {
        due: Some("tomorrow".into()),
        ..record("cccccccccccccccc", "bad due")
    };
    let bad_uid = record("x", "bad id");
    let fine = record("dddddddddddddddd", "fine");
    posted(
        &app,
        "p2",
        &todo_sync::encode(&[future, bad_due, bad_uid, fine])[0],
    );
    app.agent.sync_todos().await.unwrap();
    let texts: Vec<_> = todos::listed(&app.conn())
        .unwrap()
        .into_iter()
        .map(|t| t.text)
        .collect();
    assert_eq!(texts, ["fine"]);
}

#[tokio::test]
async fn who_is_in_the_group_is_asked_fresh_before_posting() {
    let app = TestApp::new(vec![]);
    settings(&app, true);
    add(&app, "buy milk");
    app.agent.sync_todos().await.unwrap();
    let asked = app
        .fake
        .asked_members
        .load(std::sync::atomic::Ordering::SeqCst);
    assert!(asked >= 1, "asked {asked} times");
}
