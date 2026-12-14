use std::sync::atomic::Ordering;

use frigo_core::fake::FakeWaClient;
use frigo_core::model::MessageKind;

use super::*;
use crate::testing::{ANNA, TestApp, media, text};

const ME: &str = "me@s.whatsapp.net";

fn app() -> TestApp {
    with(FakeWaClient::new(vec![]))
}

fn with(fake: FakeWaClient) -> TestApp {
    let mut photo = text("photo", ANNA, "", 2);
    photo.kind = MessageKind::Image;
    photo.media = Some(media("image/jpeg"));
    let messages = vec![text("1", ANNA, "a", 1), photo, text("2", ME, "b", 3)];
    let app = TestApp::with(fake, messages);
    app.name(ANNA, "Anna");
    let on = Settings {
        enabled: true,
        ask: false,
        ..Default::default()
    };
    app.agent.set_settings(on).unwrap();
    app
}

fn file(app: &TestApp, name: &str) -> String {
    let path = app.dir.path().join(name);
    std::fs::write(&path, "content").unwrap();
    path.to_string_lossy().into_owned()
}

fn sent(app: &TestApp) -> Vec<String> {
    let sent = app.fake.sent.lock().unwrap();
    sent.iter().map(|(_, what)| what.clone()).collect()
}

fn results(app: &TestApp) -> Vec<String> {
    let all = app.agent.activity(100).unwrap();
    all.into_iter().map(|e| e.result).collect()
}

#[tokio::test]
async fn text_and_files_go_out_in_order() {
    let app = app();
    let chat = app.chat(ANNA);
    let answer = app.agent.send(&chat, Some("hi"), &[], None).await.unwrap();
    assert_eq!(answer, "Sent to \"Anna\".");

    let files = [file(&app, "a.pdf"), file(&app, "b.pdf")];
    let reply = app.agent.refs.message(&Jid(ANNA.into()), "1");
    let answer = app
        .agent
        .send(&chat, Some("here"), &files, Some(&reply))
        .await;
    assert_eq!(answer.unwrap(), "Sent to \"Anna\", with 2 files.");
    let sent = sent(&app);
    assert_eq!(sent[..2], ["hi", "here"]);
    assert!(sent[2].ends_with("b.pdf"));
    assert_eq!(results(&app), ["sent", "sent"]);
}

#[tokio::test]
async fn one_bad_file_stops_the_whole_send() {
    let app = app();
    let good = file(&app, "good.pdf");
    let path = |p: std::path::PathBuf| p.to_string_lossy().into_owned();
    for (bad, problem) in [
        (path(app.dir.path().join("missing.pdf")), "cannot read"),
        (path(app.dir.path().into()), "is not a file"),
        ("relative.pdf".into(), "is not a full path"),
        ("m-zzzzzzzz".into(), "I don't know this message"),
    ] {
        let files = [good.clone(), bad];
        let error = app.agent.send(&app.chat(ANNA), None, &files, None).await;
        let error = format!("{:#}", error.unwrap_err());
        assert!(error.contains(problem), "{error}");
    }
    let many = vec![good.clone(); 11];
    let error = app.agent.send(&app.chat(ANNA), None, &many, None).await;
    assert!(error.unwrap_err().to_string().contains("at most 10 files"));
    let nothing = app.agent.send(&app.chat(ANNA), Some(" "), &[], None).await;
    assert!(nothing.is_err());
    assert!(sent(&app).is_empty());
}

#[tokio::test]
async fn a_file_that_is_too_large_is_refused() {
    let mut app = app();
    std::sync::Arc::get_mut(&mut app.agent).unwrap().most_bytes = 3;
    let files = [file(&app, "a.pdf")];
    let error = app.agent.send(&app.chat(ANNA), None, &files, None).await;
    assert!(error.unwrap_err().to_string().contains("is too large"));
    assert!(sent(&app).is_empty());
}

#[tokio::test]
async fn a_photo_of_a_message_can_be_sent_on() {
    let app = app();
    let photo = app.agent.refs.message(&Jid(ANNA.into()), "photo");
    let answer = app.agent.send(&app.chat(ME), None, &[photo], None).await;
    assert!(answer.unwrap().ends_with("with 1 file."));
    assert!(sent(&app)[0].ends_with(".jpg"));
}

#[tokio::test]
async fn a_send_that_fails_says_so() {
    let mut fake = FakeWaClient::new(vec![]);
    fake.fail_sends = true;
    let app = with(fake);
    let answer = app.agent.send(&app.chat(ANNA), Some("hi"), &[], None).await;
    let answer = answer.unwrap();
    assert!(answer.starts_with("Not sent: ") && answer.ends_with("Nothing else was tried."));
    assert_eq!(results(&app), ["not sent"]);
}

#[tokio::test(start_paused = true)]
async fn a_send_without_an_answer_is_not_repeated() {
    let mut fake = FakeWaClient::new(vec![]);
    fake.never_answers = true;
    let app = with(fake);
    let answer = app.agent.send(&app.chat(ANNA), Some("hi"), &[], None).await;
    assert!(answer.unwrap().contains("Don't send it again"));
    assert_eq!(results(&app), ["not confirmed"]);
}

#[tokio::test]
async fn thirty_sends_a_day_and_the_own_chat_is_free() {
    let app = app();
    let add = |ts, count| {
        let conn = app.conn();
        for _ in 0..count {
            let entry = Entry {
                ts,
                caller: "pc".into(),
                action: "send".into(),
                chat: Some(Jid(ANNA.into())),
                detail: "text".into(),
                result: "sent".into(),
            };
            agent_log::add(&conn, &entry).unwrap();
        }
    };
    add(unix_now() - 2 * 24 * 3600, 30);
    add(unix_now(), 29);
    let anna = app.chat(ANNA);
    app.agent.send(&anna, Some("30"), &[], None).await.unwrap();
    let error = app.agent.send(&anna, Some("31"), &[], None).await;
    let error = error.unwrap_err().to_string();
    assert!(
        error.starts_with("Limit reached: 30 sends to other people"),
        "{error}"
    );
    let own = app.agent.send(&app.chat(ME), Some("note"), &[], None).await;
    own.unwrap();
    assert_eq!(sent(&app), ["30", "note"]);
}

#[tokio::test(start_paused = true)]
async fn sends_are_three_seconds_apart() {
    let app = app();
    let (start, chat) = (Instant::now(), app.chat(ANNA));
    let (a, b) = tokio::join!(
        app.agent.send(&chat, Some("a"), &[], None),
        app.agent.send(&chat, Some("b"), &[], None)
    );
    (a.unwrap(), b.unwrap());
    assert!(start.elapsed() >= PAUSE);
    assert_eq!(sent(&app).len(), 2);
}

#[tokio::test]
async fn the_user_can_be_asked_first() {
    let app = app();
    let chat = app.chat(ANNA);
    app.desk.refuses.store(true, Ordering::SeqCst);
    let free = app.agent.send(&chat, Some("not asked"), &[], None).await;
    assert_eq!(free.unwrap(), "Sent to \"Anna\".");
    assert!(app.desk.asked.lock().unwrap().is_empty());

    let ask = Settings {
        enabled: true,
        ask: true,
        ..Default::default()
    };
    app.agent.set_settings(ask).unwrap();
    assert_eq!(app.agent.settings().unwrap(), ask);
    let refused = app.agent.send(&chat, Some("asked"), &[], None).await;
    assert_eq!(refused.unwrap(), "The user chose not to send it.");
    assert_eq!(app.desk.asked.lock().unwrap()[0].text, "asked");
    assert_eq!(sent(&app), ["not asked"]);
}

#[tokio::test]
async fn a_draft_reaches_the_window() {
    let app = app();
    let chat = app.chat(ANNA);
    let files = [file(&app, "a.pdf")];
    let reply = app.agent.refs.message(&Jid(ANNA.into()), "1");
    let answer = app
        .agent
        .draft(&chat, Some("look"), &files, Some(&reply))
        .await;
    assert!(answer.unwrap().starts_with("Drafted for \"Anna\""));
    let expected = Draft {
        chat: Jid(ANNA.into()),
        name: "Anna".into(),
        text: "look".into(),
        files: vec![files[0].clone().into()],
        quoted: Some("1".into()),
    };
    assert_eq!(app.desk.drafts.lock().unwrap()[..], [expected]);

    *app.desk.drafted.lock().unwrap() = crate::Drafted::BoxInUse;
    let answer = app.agent.draft(&chat, Some("look"), &[], None).await;
    assert_eq!(
        answer.unwrap(),
        "The message box of \"Anna\" is not empty, so nothing was changed."
    );
    *app.desk.drafted.lock().unwrap() = crate::Drafted::UserInChat;
    let answer = app.agent.draft(&chat, Some("look"), &[], None).await;
    assert_eq!(
        answer.unwrap(),
        "The user is writing in the chat with \"Anna\" right now, so nothing was changed."
    );
    assert!(sent(&app).is_empty());
}

#[tokio::test]
async fn the_log_has_no_content() {
    let app = app();
    let chat = app.chat(ANNA);
    let files = [file(&app, "private.pdf")];
    let sent = app.agent.send(&chat, Some("secret"), &files, None).await;
    sent.unwrap();
    app.agent.read_chat(&chat, 30, None, None).unwrap();
    app.agent.search_messages("secret", None, 5).unwrap();
    app.agent.find_chats(Some("Anna")).unwrap();
    let all = app.agent.activity(10).unwrap();
    let text = serde_json::to_string(&all).unwrap();
    for word in ["secret", "private", "Anna"] {
        assert!(!text.contains(word), "{text}");
    }
    let details: Vec<&str> = all.iter().rev().map(|e| e.detail.as_str()).collect();
    assert_eq!(details[..2], ["text, 1 file", "3 messages"]);
    assert_eq!(all.len(), 4);
}

#[tokio::test]
async fn a_chat_can_be_muted_pinned_and_archived() {
    let app = app();
    let chat = app.chat(ANNA);
    let anna = || {
        let chats = app.agent.runtime.chats().unwrap();
        chats.into_iter().find(|c| c.jid.0 == ANNA).unwrap()
    };
    let change = |mute, pinned, archived| app.agent.change_chat(&chat, mute, pinned, archived);
    let answer = change(Some("week"), Some(true), None).await.unwrap();
    assert_eq!(answer, "\"Anna\" is now muted for a week, pinned.");
    assert!(anna().muted && anna().pinned);
    change(Some("off"), None, Some(true)).await.unwrap();
    assert!(!anna().muted && anna().archived);
    let error = change(Some("sometimes"), None, None).await.unwrap_err();
    assert!(error.to_string().contains("8h, week, always or off"));
    assert!(change(None, None, None).await.is_err());
}

#[tokio::test]
async fn only_files_on_this_pc_are_touched() {
    let app = app();
    for path in [
        r"\\server\share\a.pdf",
        "//server/share/a.pdf",
        r"\\?\UNC\server\share\a.pdf",
        r"\\.\pipe\something",
    ] {
        let error = app
            .agent
            .send(&app.chat(ANNA), None, &[path.into()], None)
            .await;
        let error = error.unwrap_err().to_string();
        assert!(error.contains("is not on this PC"), "{error}");
    }
    let file = file(&app, "a.pdf");
    let long = format!(r"\\?\{file}");
    let answer = app.agent.send(&app.chat(ANNA), None, &[long], None).await;
    answer.unwrap();
}

#[tokio::test]
async fn nothing_is_sent_that_cannot_be_noted() {
    let app = app();
    let no_log = "ALTER TABLE agent_log RENAME COLUMN detail TO other";
    app.conn().execute_batch(no_log).unwrap();
    let answer = app.agent.send(&app.chat(ANNA), Some("a"), &[], None).await;
    assert!(answer.is_err());
    assert!(sent(&app).is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_send_counts_even_if_nobody_waits_for_it() {
    let mut fake = FakeWaClient::new(vec![]);
    fake.never_answers = true;
    let app = with(fake);
    let chat = app.chat(ANNA);
    let send = app.agent.send(&chat, Some("a"), &[], None);
    let gone = tokio::time::timeout(Duration::from_secs(1), send).await;
    assert!(gone.is_err());
    assert_eq!(results(&app), ["not confirmed"]);
}

#[tokio::test]
async fn private_files_can_only_be_drafted() {
    let app = app();
    let chat = app.chat(ANNA);
    std::fs::create_dir(app.dir.path().join(".ssh")).unwrap();
    let key = file(&app, ".ssh/key.txt");
    let hidden = file(&app, "hidden.txt");
    let hide = std::process::Command::new("attrib")
        .args(["+h", &hidden])
        .status();
    assert!(hide.unwrap().success());
    std::fs::create_dir(app.dir.path().join("vault")).unwrap();
    let in_hidden = file(&app, "vault/open.txt");
    let vault = app.dir.path().join("vault");
    let hide = std::process::Command::new("attrib")
        .arg("+h")
        .arg(&vault)
        .status();
    assert!(hide.unwrap().success());
    let programs = std::env::var("APPDATA").unwrap();
    let programs = std::fs::read_dir(programs).unwrap().flatten();
    let of_a_program = programs
        .flat_map(|folder| {
            std::fs::read_dir(folder.path())
                .into_iter()
                .flatten()
                .flatten()
        })
        .find(|f| f.path().is_file())
        .unwrap();
    let of_a_program = of_a_program.path().to_string_lossy().into_owned();
    for private in [key, hidden, in_hidden, of_a_program] {
        let files = [private];
        let error = app.agent.send(&chat, None, &files, None).await;
        let error = error.unwrap_err().to_string();
        assert!(error.contains("Draft it instead"), "{error}");
        app.agent.draft(&chat, None, &files, None).await.unwrap();
    }
    assert!(sent(&app).is_empty());

    // What came in a chat can go out again, also by its path.
    let photo = app.agent.refs.message(&Jid(ANNA.into()), "photo");
    let photo = app.agent.get_file(&photo).await.unwrap();
    app.agent.send(&chat, None, &[photo], None).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn turning_it_off_stops_what_is_waiting() {
    changed_while_waiting(false, false, "turned off").await;
}

#[tokio::test(start_paused = true)]
async fn asking_also_holds_for_what_is_waiting() {
    changed_while_waiting(true, true, "now wants to be asked").await;
}

async fn changed_while_waiting(enabled: bool, ask: bool, why: &str) {
    let app = app();
    let chat = app.chat(ANNA);
    app.agent.send(&chat, Some("a"), &[], None).await.unwrap();
    let off = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        app.agent
            .set_settings(Settings {
                enabled,
                ask,
                ..Default::default()
            })
            .unwrap();
    };
    let (answer, ()) = tokio::join!(app.agent.send(&chat, Some("b"), &[], None), off);
    let error = answer.unwrap_err().to_string();
    assert!(error.contains(why), "{error}");
    assert_eq!(sent(&app), ["a"]);
}

#[tokio::test(start_paused = true)]
async fn an_unanswered_question_sends_nothing_in_time() {
    let app = app();
    app.agent
        .set_settings(Settings {
            enabled: true,
            ask: true,
            ..Default::default()
        })
        .unwrap();
    app.desk.silent.store(true, Ordering::SeqCst);
    let start = Instant::now();
    let answer = app.agent.send(&app.chat(ANNA), Some("a"), &[], None).await;
    assert_eq!(
        answer.unwrap(),
        "The user did not answer in time, so nothing was sent."
    );
    assert!(start.elapsed() < Duration::from_secs(45));
    assert!(sent(&app).is_empty());
    assert_eq!(results(&app), ["not sent"]);
}

#[tokio::test(start_paused = true)]
async fn an_answer_comes_before_the_assistant_gives_up() {
    let mut fake = FakeWaClient::new(vec![]);
    fake.never_answers = true;
    let app = with(fake);
    let files = [
        file(&app, "a.pdf"),
        file(&app, "b.pdf"),
        file(&app, "c.pdf"),
    ];
    let start = Instant::now();
    let answer = app.agent.send(&app.chat(ANNA), None, &files, None).await;
    assert!(start.elapsed() <= Duration::from_secs(45));
    let answer = answer.unwrap();
    assert!(answer.contains("may still arrive"), "{answer}");
    assert!(answer.contains("2 were not sent"), "{answer}");
    assert_eq!(results(&app), ["not confirmed"]);
}

#[tokio::test(start_paused = true)]
async fn a_send_that_waits_too_long_for_its_turn_is_not_made() {
    let app = app();
    // Another send that doesn't end.
    let _busy = app.agent.last_send.lock().await;
    let answer = app.agent.send(&app.chat(ANNA), Some("b"), &[], None).await;
    let answer = answer.unwrap();
    assert!(answer.starts_with("Not sent: another send"), "{answer}");
    assert!(sent(&app).is_empty());
}

#[tokio::test]
async fn the_assistant_can_forward_and_it_counts() {
    let app = app();
    let photo = app.agent.refs.message(&Jid(ANNA.into()), "photo");
    let chats = [app.chat(ME), app.chat(ANNA)];
    let answer = app.agent.forward(&photo, &chats).await.unwrap();
    assert_eq!(answer.lines().count(), 2, "{answer}");
    assert!(answer.contains("forwarded"), "{answer}");
    let sent = sent(&app);
    assert_eq!(sent, ["forwarded photo", "forwarded photo"]);
    let own = Some(&Jid(ME.into()));
    let counted = app
        .agent
        .runtime
        .with_writer(|c| agent_log::sends_since(c, 0, own))
        .unwrap();
    assert_eq!(counted, 1, "the own chat is free");
}

#[tokio::test]
async fn forwarding_also_asks_first_when_the_user_wants() {
    let app = app();
    let ask = Settings {
        enabled: true,
        ask: true,
        ..Default::default()
    };
    app.agent.set_settings(ask).unwrap();
    app.desk.refuses.store(true, Ordering::SeqCst);
    let photo = app.agent.refs.message(&Jid(ANNA.into()), "photo");
    let answer = app.agent.forward(&photo, &[app.chat(ANNA)]).await.unwrap();
    assert_eq!(answer, "The user chose not to forward it.");
    let asked = app.desk.asked.lock().unwrap().clone();
    assert!(
        asked[0].name.contains("Anna") && asked[0].text.starts_with("Forward"),
        "{asked:?}"
    );
    assert!(sent(&app).is_empty());
}

#[tokio::test]
async fn forwarding_to_no_chat_is_refused() {
    let app = app();
    let photo = app.agent.refs.message(&Jid(ANNA.into()), "photo");
    let error = app.agent.forward(&photo, &[]).await.unwrap_err();
    assert!(error.to_string().contains("1 to 5 chats"), "{error}");
}

#[tokio::test]
async fn polls_are_sent_and_count_as_sends() {
    let app = app();
    let options = ["Pizza".to_string(), "Sushi".to_string()];
    let answer = app
        .agent
        .poll(&app.chat(ANNA), "Dinner?", &options, false)
        .await
        .unwrap();
    assert!(answer.contains("Anna"), "{answer}");
    assert_eq!(sent(&app), ["poll Dinner?"]);
    let counted = app
        .agent
        .runtime
        .with_writer(|c| agent_log::sends_since(c, 0, Some(&Jid(ME.into()))))
        .unwrap();
    assert_eq!(counted, 1);
}

#[tokio::test]
async fn polls_also_ask_first_when_the_user_wants() {
    let app = app();
    let ask = Settings {
        enabled: true,
        ask: true,
        ..Default::default()
    };
    app.agent.set_settings(ask).unwrap();
    app.desk.refuses.store(true, Ordering::SeqCst);
    let options = ["Pizza".to_string(), "Sushi".to_string()];
    let answer = app
        .agent
        .poll(&app.chat(ANNA), "Dinner?", &options, false)
        .await
        .unwrap();
    assert_eq!(answer, "The user chose not to send it.");
    let asked = app.desk.asked.lock().unwrap().clone();
    assert!(
        asked[0].text.contains("Dinner?") && asked[0].text.contains("Sushi"),
        "{asked:?}"
    );
    assert!(sent(&app).is_empty());
}
