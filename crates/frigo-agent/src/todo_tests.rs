use frigo_core::db::todos::{self, State};
use frigo_core::model::Message;
use frigo_core::unix_now;

use crate::testing::{ANNA, TestApp, text};

const ME: &str = "me@s.whatsapp.net";

fn mine(id: &str, words: &str, ago: i64) -> Message {
    Message {
        from_me: true,
        origin: Some(frigo_core::model::Origin::Phone),
        ..text(id, ME, words, unix_now() - ago)
    }
}

/// A question the check wrote.
fn bot(id: &str, words: &str, ago: i64) -> Message {
    Message {
        origin: Some(frigo_core::model::Origin::Assistant),
        ..mine(id, words, ago)
    }
}

fn forwarded(id: &str, words: &str, ago: i64) -> Message {
    Message {
        forwarded: true,
        ..mine(id, words, ago)
    }
}

/// The reference of a message in the own chat, as the inbox shows it.
fn line_ref(inbox: &str, words: &str) -> String {
    let line = inbox.lines().find(|l| l.contains(words)).unwrap();
    line.split(' ').next().unwrap().to_string()
}

fn batch(inbox: &str) -> u64 {
    inbox
        .strip_prefix("batch ")
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

fn listed(app: &TestApp) -> Vec<todos::Todo> {
    todos::listed(&app.conn()).unwrap()
}

fn on(app: &TestApp) {
    app.agent
        .set_settings(crate::Settings {
            enabled: true,
            here: true,
            ..Default::default()
        })
        .unwrap();
}

#[test]
fn nothing_new_is_said_exactly() {
    let app = TestApp::new(vec![text("1", ANNA, "hi", unix_now() - 60)]);
    on(&app);
    assert_eq!(app.agent.inbox().unwrap(), "nothing new");
    assert!(!app.agent.has_new().unwrap());
}

#[test]
fn inbox_shows_new_own_chat_messages_and_open_todos() {
    let app = TestApp::new(vec![
        mine("1", "buy milk tomorrow", 120),
        text("2", ANNA, "secret plans", 60),
    ]);
    on(&app);
    assert!(app.agent.has_new().unwrap());
    let inbox = app.agent.inbox().unwrap();
    assert!(inbox.starts_with("batch 1 | now "), "{inbox}");
    assert!(inbox.contains("You: buy milk tomorrow"), "{inbox}");
    assert!(line_ref(&inbox, "buy milk").starts_with("m-"));
    assert!(inbox.contains("Open to-dos:"), "{inbox}");
    assert!(!inbox.contains("secret plans"));
}

#[test]
fn requests_and_answers_are_left_out() {
    let app = TestApp::new(vec![mine("1", "@Claude do x", 120), mine("2", "🤖 ok", 60)]);
    on(&app);
    assert!(!app.agent.has_new().unwrap());
    assert_eq!(app.agent.inbox().unwrap(), "nothing new");
}

#[test]
fn forwarded_messages_are_marked() {
    let app = TestApp::new(vec![forwarded("1", "pay the rent", 60)]);
    on(&app);
    let inbox = app.agent.inbox().unwrap();
    assert!(inbox.contains("↪ forwarded: pay the rent"), "{inbox}");
}

#[test]
fn long_texts_are_cut() {
    let app = TestApp::new(vec![mine("1", &"a".repeat(600), 60)]);
    on(&app);
    let inbox = app.agent.inbox().unwrap();
    assert!(inbox.contains(&format!("{}…", "a".repeat(500))));
    assert!(!inbox.contains(&"a".repeat(501)));
}

#[test]
fn apply_adds_and_advances() {
    let app = TestApp::new(vec![mine("1", "buy milk", 60)]);
    on(&app);
    let inbox = app.agent.inbox().unwrap();
    let changes = format!(
        r#"{{"batch":{},"add":[{{"text":"Buy milk","category":"everyday","due":"2026-12-15T18:00","source":"{}"}}]}}"#,
        batch(&inbox),
        line_ref(&inbox, "buy milk")
    );
    let answer = app.agent.apply(&changes).unwrap();
    assert_eq!(
        answer,
        "Applied: added 1, updated 0, probably done 0, done 0."
    );
    assert_eq!(app.agent.inbox().unwrap(), "nothing new");
    let all = listed(&app);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].due.as_deref(), Some("2026-12-15T18:00"));
}

#[test]
fn the_same_batch_twice_changes_nothing() {
    let app = TestApp::new(vec![mine("1", "buy milk", 60)]);
    on(&app);
    let inbox = app.agent.inbox().unwrap();
    let changes = format!(
        r#"{{"batch":{},"add":[{{"text":"Buy milk","category":"everyday","source":"{}"}}]}}"#,
        batch(&inbox),
        line_ref(&inbox, "buy milk")
    );
    app.agent.apply(&changes).unwrap();
    let again = app.agent.apply(&changes).unwrap();
    assert!(again.contains("already applied"), "{again}");
    assert_eq!(listed(&app).len(), 1);
}

fn with_todo(app: &TestApp, words: &str) -> (i64, String) {
    let inbox = app.agent.inbox().unwrap();
    let changes = format!(
        r#"{{"batch":{},"add":[{{"text":"Buy milk","category":"everyday","source":"{}"}}]}}"#,
        batch(&inbox),
        line_ref(&inbox, words)
    );
    app.agent.apply(&changes).unwrap();
    (listed(app)[0].id, line_ref(&inbox, words))
}

#[test]
fn forwarded_done_is_refused() {
    let app = TestApp::new(vec![mine("1", "buy milk", 120)]);
    on(&app);
    let (id, _) = with_todo(&app, "buy milk");
    store(&app, forwarded("2", "done, bought the milk", 60));
    let inbox = app.agent.inbox().unwrap();
    let changes = format!(
        r#"{{"batch":{},"done":[{{"id":{id},"source":"{}"}}]}}"#,
        batch(&inbox),
        line_ref(&inbox, "bought the milk")
    );
    let error = app.agent.apply(&changes).unwrap_err().to_string();
    assert!(error.contains("forwarded"), "{error}");
    assert_eq!(
        todos::get(&app.conn(), id).unwrap().unwrap().state,
        State::Open
    );
    assert_ne!(
        app.agent.inbox().unwrap(),
        "nothing new",
        "nothing was applied"
    );
}

fn store(app: &TestApp, message: Message) {
    frigo_core::sync::apply(&app.conn(), frigo_core::wa::WaEvent::Message(message), None).unwrap();
}

#[test]
fn done_from_the_users_own_message_works() {
    let app = TestApp::new(vec![mine("1", "buy milk", 120)]);
    on(&app);
    let (id, _) = with_todo(&app, "buy milk");
    store(&app, mine("2", "bought the milk", 60));
    let inbox = app.agent.inbox().unwrap();
    let changes = format!(
        r#"{{"batch":{},"done":[{{"id":{id},"source":"{}"}}]}}"#,
        batch(&inbox),
        line_ref(&inbox, "bought the milk")
    );
    app.agent.apply(&changes).unwrap();
    assert_eq!(
        todos::get(&app.conn(), id).unwrap().unwrap().state,
        State::Done
    );
}

#[test]
fn probably_done_needs_evidence() {
    let app = TestApp::new(vec![mine("1", "buy milk", 120)]);
    on(&app);
    let (id, source) = with_todo(&app, "buy milk");
    store(&app, forwarded("2", "Anna: I got the milk", 60));
    let inbox = app.agent.inbox().unwrap();
    let n = batch(&inbox);
    let without = format!(
        r#"{{"batch":{n},"probably_done":[{{"id":{id},"evidence":" ","source":"{source}"}}]}}"#
    );
    assert!(app.agent.apply(&without).is_err());
    let with = format!(
        r#"{{"batch":{n},"probably_done":[{{"id":{id},"evidence":"Anna says she got it","source":"{}"}}]}}"#,
        line_ref(&inbox, "got the milk")
    );
    app.agent.apply(&with).unwrap();
    let todo = todos::get(&app.conn(), id).unwrap().unwrap();
    assert_eq!(
        (todo.state, todo.evidence.as_deref()),
        (State::ProbablyDone, Some("Anna says she got it"))
    );
}

#[test]
fn a_check_that_never_applies_changes_nothing() {
    let app = TestApp::new(vec![mine("1", "buy milk", 60)]);
    on(&app);
    let first = app.agent.inbox().unwrap();
    let second = app.agent.inbox().unwrap();
    assert!(second.contains("buy milk"));
    assert_eq!(batch(&first), batch(&second));
}

#[test]
fn context_reads_only_the_own_chat() {
    let app = TestApp::new(vec![
        mine("1", "before", 300),
        mine("2", "buy milk", 60),
        text("3", ANNA, "hers", 30),
    ]);
    on(&app);
    let inbox = app.agent.inbox().unwrap();
    let around = app
        .agent
        .context(&line_ref(&inbox, "buy milk"), 10, 3)
        .unwrap();
    assert!(
        around.contains("before") && around.contains("buy milk"),
        "{around}"
    );
    let hers = app
        .agent
        .refs
        .message(&frigo_core::model::Jid(ANNA.into()), "3");
    assert!(app.agent.context(&hers, 10, 3).is_err());
}

#[test]
fn a_wrong_category_or_unknown_source_is_refused() {
    let app = TestApp::new(vec![mine("1", "buy milk", 60)]);
    on(&app);
    let inbox = app.agent.inbox().unwrap();
    let (n, source) = (batch(&inbox), line_ref(&inbox, "buy milk"));
    let wrong =
        format!(r#"{{"batch":{n},"add":[{{"text":"x","category":"work","source":"{source}"}}]}}"#);
    assert!(
        app.agent
            .apply(&wrong)
            .unwrap_err()
            .to_string()
            .contains("category")
    );
    let unknown = format!(
        r#"{{"batch":{n},"add":[{{"text":"x","category":"everyday","source":"m-zzzzzzzz"}}]}}"#
    );
    assert!(app.agent.apply(&unknown).is_err());
    assert!(listed(&app).is_empty());
    assert_ne!(app.agent.inbox().unwrap(), "nothing new");
}

#[test]
fn the_check_needs_the_assistant_on() {
    let app = TestApp::new(vec![mine("1", "buy milk", 60)]);
    assert!(app.agent.inbox().is_err());
}

#[test]
fn at_most_50_messages_a_batch() {
    let messages = (0..60)
        .map(|i| mine(&i.to_string(), &format!("note {i}"), 1000 - i))
        .collect();
    let app = TestApp::new(messages);
    on(&app);
    let inbox = app.agent.inbox().unwrap();
    let has = |text: &str, n: u32| text.lines().any(|l| l.ends_with(&format!("note {n}")));
    assert!(has(&inbox, 49) && !has(&inbox, 50), "{inbox}");
    app.agent
        .apply(&format!(r#"{{"batch":{}}}"#, batch(&inbox)))
        .unwrap();
    let rest = app.agent.inbox().unwrap();
    assert!(has(&rest, 50) && has(&rest, 59) && !has(&rest, 49));
    assert_eq!(batch(&rest), 2);
}

#[test]
fn apply_writes_the_page() {
    let app = TestApp::new(vec![mine("1", "buy milk", 60)]);
    on(&app);
    with_todo(&app, "buy milk");
    let page = std::fs::read_to_string(app.dir.path().join("todos.html")).unwrap();
    assert!(page.contains("Buy milk"), "{page}");
}

#[tokio::test]
async fn nothing_new_starts_nothing() {
    let app = TestApp::new(vec![]);
    on(&app);
    let folder = app.dir.path().join("check");
    let answer = app
        .agent
        .run_check(
            std::path::Path::new(r"C:\no\claude.exe"),
            std::path::Path::new("mcp.exe"),
            &folder,
        )
        .await;
    assert_eq!(answer.unwrap(), "nothing new");
    assert_eq!(app.agent.last_check().unwrap(), None);
}

#[tokio::test]
async fn a_check_is_refused_while_the_assistant_is_off() {
    let app = TestApp::new(vec![mine("1", "buy milk", 60)]);
    let folder = app.dir.path().join("check");
    let answer = app
        .agent
        .run_check(
            std::path::Path::new(r"C:\no\claude.exe"),
            std::path::Path::new("mcp.exe"),
            &folder,
        )
        .await;
    assert!(answer.is_err());
}

#[tokio::test]
async fn a_check_that_cannot_start_ends_its_token() {
    let app = TestApp::new(vec![mine("1", "buy milk", 60)]);
    on(&app);
    let folder = app.dir.path().join("check");
    let answer = app
        .agent
        .run_check(
            std::path::Path::new(r"C:\no\claude.exe"),
            std::path::Path::new("mcp.exe"),
            &folder,
        )
        .await;
    assert!(answer.is_err());
    assert!(!app.agent.checking());
    assert!(!folder.join("mcp.json").exists());
    let log = app.agent.activity(1).unwrap();
    assert_eq!(
        (log[0].caller.as_str(), log[0].action.as_str()),
        ("check", "check")
    );
    assert!(log[0].result.starts_with("failed"), "{}", log[0].result);
    assert_ne!(
        app.agent.inbox().unwrap(),
        "nothing new",
        "the messages wait for the next check"
    );
}

#[test]
fn a_message_stored_late_is_still_offered() {
    let app = TestApp::new(vec![mine("1", "written later, stored first", 60)]);
    on(&app);
    let inbox = app.agent.inbox().unwrap();
    app.agent
        .apply(&format!(r#"{{"batch":{}}}"#, batch(&inbox)))
        .unwrap();
    // Written on the phone while it was offline: older than the one handled, stored after it.
    store(&app, mine("2", "comprare latte", 600));
    let inbox = app.agent.inbox().unwrap();
    assert!(inbox.contains("comprare latte"), "{inbox}");
}

#[test]
fn a_check_ends_even_when_it_is_dropped() {
    let app = TestApp::new(vec![]);
    let (guard, token) = app.agent.begin_check().unwrap();
    assert!(app.agent.checking());
    assert!(app.agent.begin_check().is_none(), "never two at once");
    drop(guard);
    assert!(!app.agent.checking());
    assert_eq!(app.agent.caller(Some(&token)), crate::Caller::Nobody);
}

fn own_texts(app: &TestApp) -> Vec<String> {
    let me = frigo_core::model::Jid(ME.into());
    frigo_core::db::messages::page(&app.conn(), &me, None, 50)
        .unwrap()
        .into_iter()
        .filter_map(|m| m.text)
        .collect()
}

#[tokio::test]
async fn the_check_can_ask_once_in_the_own_chat() {
    let app = TestApp::new(vec![mine("1", "chiamare Marco", 60)]);
    on(&app);
    assert!(
        app.agent.ask_user("Which Marco?").is_err(),
        "only after reading the inbox"
    );
    app.agent.inbox().unwrap();
    app.agent.ask_user("Which Marco, and by when?").unwrap();
    assert!(
        own_texts(&app).contains(&"🤖 Which Marco, and by when?".to_string()),
        "{:?}",
        own_texts(&app)
    );
    assert!(
        app.agent.ask_user("And another thing?").is_err(),
        "one question a check"
    );
    assert!(app.agent.ask_user(&"x".repeat(501)).is_err());
    let log = app.agent.activity(1).unwrap();
    assert_eq!(
        (log[0].action.as_str(), log[0].detail.as_str()),
        ("ask", "1 question")
    );
}

#[tokio::test]
async fn its_questions_are_shown_but_start_nothing() {
    let app = TestApp::new(vec![mine("1", "chiamare Marco", 120)]);
    on(&app);
    let inbox = app.agent.inbox().unwrap();
    app.agent
        .apply(&format!(r#"{{"batch":{}}}"#, batch(&inbox)))
        .unwrap();
    store(&app, bot("2", "🤖 Which Marco?", 90));
    assert!(!app.agent.has_new().unwrap());
    assert_eq!(app.agent.inbox().unwrap(), "nothing new");
    store(&app, mine("3", "quello del calcetto", 60));
    let inbox = app.agent.inbox().unwrap();
    assert!(inbox.contains("🤖 you asked: Which Marco?"), "{inbox}");
    assert!(inbox.contains("You: quello del calcetto"), "{inbox}");
}

#[test]
fn a_question_cannot_mark_a_todo_done() {
    let app = TestApp::new(vec![mine("1", "buy milk", 120)]);
    on(&app);
    let (id, _) = with_todo(&app, "buy milk");
    store(&app, bot("2", "🤖 Did you buy the milk?", 90));
    store(&app, mine("3", "not yet", 60));
    let inbox = app.agent.inbox().unwrap();
    let changes = format!(
        r#"{{"batch":{},"done":[{{"id":{id},"source":"{}"}}]}}"#,
        batch(&inbox),
        line_ref(&inbox, "Did you buy")
    );
    assert!(app.agent.apply(&changes).is_err());
    assert_eq!(
        todos::get(&app.conn(), id).unwrap().unwrap().state,
        State::Open
    );
}

#[tokio::test]
async fn a_new_pc_is_not_the_main_device() {
    let app = TestApp::new(vec![mine("1", "buy milk", 60)]);
    app.agent
        .set_settings(crate::Settings {
            enabled: true,
            ..Default::default()
        })
        .unwrap();
    assert!(!app.agent.settings().unwrap().here);
    let folder = app.dir.path().join("check");
    let refused = app
        .agent
        .run_check(
            std::path::Path::new(r"C:\no\claude.exe"),
            std::path::Path::new("mcp.exe"),
            &folder,
        )
        .await;
    assert!(refused.unwrap_err().to_string().contains("main device"));
}

#[test]
fn a_pc_that_ran_checks_stays_the_main_device() {
    let app = TestApp::new(vec![mine("1", "buy milk", 60)]);
    on(&app);
    with_todo(&app, "buy milk");
    app.conn()
        .execute("DELETE FROM kv WHERE key = 'agent.here'", [])
        .unwrap();
    assert!(app.agent.settings().unwrap().here);
}

#[test]
fn done_ones_stay_in_the_list_for_a_week() {
    let app = TestApp::new(vec![mine("1", "buy milk", 60)]);
    on(&app);
    let (id, _) = with_todo(&app, "buy milk");
    app.agent.set_todo_state(id, State::Done).unwrap();
    let all = app.agent.todos().unwrap();
    assert_eq!((all.len(), all[0].state), (1, State::Done));
}

#[test]
fn closing_a_todo_the_user_already_closed_changes_nothing() {
    let app = TestApp::new(vec![mine("1", "buy milk", 120)]);
    on(&app);
    let (id, _) = with_todo(&app, "buy milk");
    store(&app, mine("2", "bought the milk", 60));
    let inbox = app.agent.inbox().unwrap();
    // Ticked in the window while the check was running.
    app.agent.set_todo_state(id, State::Dismissed).unwrap();
    let changes = format!(
        r#"{{"batch":{},"done":[{{"id":{id},"source":"{}"}}]}}"#,
        batch(&inbox),
        line_ref(&inbox, "bought the milk")
    );
    app.agent.apply(&changes).unwrap();
    assert_eq!(
        todos::get(&app.conn(), id).unwrap().unwrap().state,
        State::Dismissed
    );
    assert_eq!(
        app.agent.inbox().unwrap(),
        "nothing new",
        "the batch was saved"
    );
}

#[test]
fn an_update_needs_text_and_trims_it() {
    let app = TestApp::new(vec![mine("1", "buy milk", 120)]);
    on(&app);
    let (id, source) = with_todo(&app, "buy milk");
    store(&app, mine("2", "two litres", 60));
    let inbox = app.agent.inbox().unwrap();
    let n = batch(&inbox);
    let empty =
        format!(r#"{{"batch":{n},"update":[{{"id":{id},"text":"  ","source":"{source}"}}]}}"#);
    assert!(app.agent.apply(&empty).is_err());
    let padded = format!(
        r#"{{"batch":{n},"update":[{{"id":{id},"text":"  Buy 2 l of milk ","source":"{source}"}}]}}"#
    );
    app.agent.apply(&padded).unwrap();
    assert_eq!(
        todos::get(&app.conn(), id).unwrap().unwrap().text,
        "Buy 2 l of milk"
    );
}

#[test]
fn the_check_ignores_other_devices() {
    let app = TestApp::new(vec![Message {
        origin: Some(frigo_core::model::Origin::Other),
        ..mine("1", "buy milk", 60)
    }]);
    on(&app);
    assert_eq!(app.agent.inbox().unwrap(), "nothing new");
}
