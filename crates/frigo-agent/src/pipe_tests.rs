use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::json;
use tokio::io::{DuplexStream, duplex};
use tokio::task::JoinHandle;

use super::*;
use crate::Settings;
use crate::testing::{ANNA, TestApp, text};

static NUMBER: AtomicU32 = AtomicU32::new(0);

fn new_name() -> String {
    let (process, number) = (std::process::id(), NUMBER.fetch_add(1, Ordering::SeqCst));
    format!(r"\\.\pipe\FrigoChat-test-{process}-{number}")
}

fn app() -> TestApp {
    let app = TestApp::new(vec![text("1", ANNA, "è 🤖", 1)]);
    let settings = Settings {
        enabled: true,
        ask: false,
        ..Default::default()
    };
    app.agent.set_settings(settings).unwrap();
    app
}

fn start(app: &TestApp, name: &str) -> JoinHandle<()> {
    let (agent, name) = (app.agent.clone(), name.to_string());
    tokio::spawn(async move { serve(agent, &name).await.unwrap() })
}

/// The assistant's side of `frigochat.exe mcp`.
struct Claude {
    to: WriteHalf<DuplexStream>,
    from: Lines<BufReader<ReadHalf<DuplexStream>>>,
}

impl Claude {
    fn new(name: &str, start_app: impl Fn() -> Result<()> + Send + Sync + 'static) -> Self {
        Self::with_token(name, start_app, None)
    }

    fn with_token(
        name: &str,
        start_app: impl Fn() -> Result<()> + Send + Sync + 'static,
        token: Option<String>,
    ) -> Self {
        let (ours, theirs) = duplex(1 << 20);
        let name = name.to_string();
        tokio::spawn(async move {
            let (input, output) = split(theirs);
            forward(input, output, &name, start_app, token)
                .await
                .unwrap();
        });
        let (from, to) = split(ours);
        Self {
            to,
            from: BufReader::new(from).lines(),
        }
    }

    fn connected(name: &str) -> Self {
        Self::new(name, || panic!("the app is running"))
    }

    async fn say(&mut self, id: u32, method: &str, params: Value) {
        let line = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        write_line(&mut self.to, &line.to_string()).await.unwrap();
    }

    async fn hear(&mut self) -> Value {
        let line = tokio::time::timeout(Duration::from_secs(30), self.from.next_line()).await;
        serde_json::from_str(&line.unwrap().unwrap().unwrap()).unwrap()
    }

    async fn call(&mut self, id: u32, tool: &str, arguments: Value) -> Value {
        let params = json!({ "name": tool, "arguments": arguments });
        self.say(id, "tools/call", params).await;
        self.hear().await
    }
}

fn said(answer: &Value) -> &str {
    answer["result"]["content"][0]["text"].as_str().unwrap()
}

#[tokio::test]
async fn lines_go_both_ways() {
    let (app, name) = (app(), new_name());
    let _server = start(&app, &name);
    tokio::time::sleep(LOOK_EVERY).await;
    let mut claude = Claude::connected(&name);
    let chat = json!({ "chat": app.chat(ANNA) });
    let answer = claude.call(1, "read_chat", chat).await;
    assert_eq!(answer["id"], 1);
    assert!(said(&answer).ends_with(": è 🤖"), "{answer}");
}

#[tokio::test]
async fn connecting_does_not_start_the_app() {
    let name = new_name();
    let mut claude = Claude::new(&name, || panic!("nobody used a tool"));
    claude.say(1, "initialize", json!({})).await;
    assert_eq!(
        claude.hear().await["result"]["serverInfo"]["name"],
        "frigochat"
    );
    claude.say(2, "tools/list", json!({})).await;
    assert_eq!(
        claude.hear().await["result"]["tools"]
            .as_array()
            .unwrap()
            .len(),
        10
    );
}

#[tokio::test]
async fn the_app_is_started_when_it_is_not_running() {
    let (app, name) = (app(), new_name());
    let (agent, pipe) = (app.agent.clone(), name.clone());
    let starts = Arc::new(AtomicU32::new(0));
    let counted = starts.clone();
    let mut claude = Claude::new(&name, move || {
        counted.fetch_add(1, Ordering::SeqCst);
        let (agent, pipe) = (agent.clone(), pipe.clone());
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(500)).await;
            serve(agent, &pipe).await
        });
        Ok(())
    });
    let answer = claude.call(1, "find_chats", json!({})).await;
    assert!(said(&answer).contains("| person |"), "{answer}");
    assert_eq!(starts.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_new_pipe_is_used_after_the_app_restarts() {
    let (app, name) = (app(), new_name());
    let server = start(&app, &name);
    tokio::time::sleep(LOOK_EVERY).await;
    let mut claude = Claude::new(&name, || Ok(()));
    claude.call(1, "find_chats", json!({})).await;

    server.abort();
    let _ = server.await;
    let _server = start(&app, &name);
    let answer = claude.call(2, "find_chats", json!({})).await;
    assert!(said(&answer).contains("| person |"), "{answer}");
}

#[tokio::test]
async fn only_reading_is_repeated_after_a_lost_connection() {
    let name = new_name();
    // An app that ends as soon as it is asked something.
    let mut first = listen(&name, true).unwrap();
    let mut claude = Claude::new(&name, || Ok(()));
    let send = json!({ "name": "send", "arguments": {} });
    claude.say(1, "tools/call", send).await;
    let find = json!({ "name": "find_chats", "arguments": {} });
    claude.say(2, "tools/call", find).await;
    first.connect().await.unwrap();
    let mut lines = BufReader::new(&mut first).lines();
    lines.next_line().await.unwrap();
    lines.next_line().await.unwrap();
    drop(first);

    let app = app();
    let _server = start(&app, &name);
    let (a, b) = (claude.hear().await, claude.hear().await);
    let (sent, found) = if a["id"] == 1 { (a, b) } else { (b, a) };
    let why = sent["error"]["message"].as_str().unwrap();
    assert!(why.starts_with("The connection to FrigoChat was lost."));
    assert!(said(&found).contains("| person |"), "{found}");
}

#[tokio::test]
async fn a_request_without_an_app_gets_an_error() {
    let mut claude = Claude::new(&new_name(), || bail!("no such program"));
    let answer = claude.call(9, "find_chats", json!({})).await;
    assert_eq!(answer["id"], 9);
    let why = &answer["error"]["message"];
    assert_eq!(why, "FrigoChat is not running and could not be started.");
}

#[tokio::test]
async fn two_clients_at_once() {
    let (app, name) = (app(), new_name());
    let _server = start(&app, &name);
    tokio::time::sleep(LOOK_EVERY).await;
    let (mut a, mut b) = (Claude::connected(&name), Claude::connected(&name));
    let (x, y) = tokio::join!(
        a.call(1, "find_chats", json!({})),
        b.call(2, "find_chats", json!({}))
    );
    assert_eq!((&x["id"], &y["id"]), (&json!(1), &json!(2)));
}

#[tokio::test]
async fn a_second_app_cannot_take_the_pipe() {
    let name = new_name();
    let _first = listen(&name, true).unwrap();
    assert!(listen(&name, true).is_err());
}

#[test]
fn the_name_belongs_to_the_user() {
    let name = name().unwrap();
    assert!(name.starts_with(r"\\.\pipe\FrigoChat-S-1-5-"), "{name}");
}

#[tokio::test]
async fn the_token_reaches_the_app() {
    let (app, name) = (app(), new_name());
    let server = start(&app, &name);
    let token = app.agent.start_check();
    let mut check = Claude::with_token(&name, || panic!("the app is running"), Some(token));
    check.say(1, "tools/list", json!({})).await;
    let list = check.hear().await;
    let tools: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(tools, ["inbox", "context", "apply", "ask_user"]);
    assert_eq!(
        said(&check.call(2, "inbox", json!({})).await),
        "nothing new"
    );
    let refused = check.call(3, "find_chats", json!({})).await;
    assert_eq!(refused["result"]["isError"], true);

    let mut stranger =
        Claude::with_token(&name, || panic!("the app is running"), Some("f".repeat(64)));
    let refused = stranger.call(1, "inbox", json!({})).await;
    assert_eq!(refused["result"]["isError"], true);
    let refused = stranger.call(2, "find_chats", json!({})).await;
    assert_eq!(refused["result"]["isError"], true);
    server.abort();
}

#[tokio::test]
async fn an_ended_check_loses_its_open_connection() {
    let (app, name) = (app(), new_name());
    let server = start(&app, &name);
    let token = app.agent.start_check();
    let mut check = Claude::with_token(&name, || panic!("the app is running"), Some(token));
    assert_eq!(
        said(&check.call(1, "inbox", json!({})).await),
        "nothing new"
    );
    app.agent.end_check();
    let refused = check.call(2, "inbox", json!({})).await;
    assert_eq!(refused["result"]["isError"], true);
    server.abort();
}
