//! The stream the writes publish: each account sees its own notes' events alone, a resume past the
//! kept window is gone, and a live stream carries what comes after it opens (`docs/api.md`, 「Events the
//! note service publishes」).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Json;
use axum::routing::{post, put};
use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::support::{Ran, Scratch, answered, held_port, note_body, sample_doc, settings};

async fn running(name: &str) -> (Scratch, Ran) {
  let scratch = Scratch::make(name);
  let (listener, listen) = held_port().await;
  let own = settings(&scratch, listen);
  (scratch, Ran::start_naming_everyone(own, listener).await)
}

/// Every event a reader's page answers, newest held last.
async fn page(ran: &Ran, key: &str, query: &str) -> Vec<serde_json::Value> {
  let (_, answer) = answered(
    ran
      .as_reader("GET", &format!("/events?{query}"), key, "member")
      .header("accept", "application/json"),
  )
  .await;
  answer["items"].as_array().expect("a page of events").clone()
}

#[tokio::test]
async fn every_write_publishes_one_event_to_its_owner() {
  let (_scratch, ran) = running("events").await;
  let doc = sample_doc(1);
  answered(ran.as_reader("POST", "/notes", "1", "member").json(&note_body("a1", "Seen", &doc))).await;
  let held = sample_doc(2);
  answered(
    ran
      .as_reader("PATCH", "/notes/a1", "1", "member")
      .json(&json!({ "version": 1, "doc": &held })),
  )
  .await;
  answered(ran.as_reader("DELETE", "/notes/a1", "1", "member")).await;
  answered(
    ran
      .as_reader("PATCH", "/notes/a1", "1", "member")
      .json(&json!({ "version": 2, "restore": true })),
  )
  .await;
  answered(ran.as_reader("DELETE", "/notes/a1", "1", "member")).await;
  answered(ran.as_reader("DELETE", "/notes/a1?purge=true", "1", "member")).await;

  let events = page(&ran, "1", "limit=100").await;
  let kinds: Vec<&str> = events.iter().map(|event| event["kind"].as_str().expect("a kind")).collect();
  assert_eq!(
    kinds,
    [
      "note.saved",
      "note.saved",
      "note.trashed",
      "note.restored",
      "note.trashed",
      "note.purged"
    ],
    "each write publishes its event, in the order they happened"
  );
  assert_eq!(events[0]["data"]["noteId"], "a1");
  assert_eq!(events[0]["data"]["owner"], "1");
}

#[tokio::test]
async fn a_reader_is_given_its_own_notes_events_alone() {
  let (_scratch, ran) = running("own-stream").await;
  let doc = sample_doc(1);
  answered(ran.as_reader("POST", "/notes", "1", "member").json(&note_body("a1", "One", &doc))).await;
  answered(ran.as_reader("POST", "/notes", "9", "member").json(&note_body("b1", "Nine", &doc))).await;

  let own: Vec<String> = page(&ran, "9", "limit=100")
    .await
    .iter()
    .map(|event| event["data"]["noteId"].as_str().expect("an id").to_owned())
    .collect();
  assert_eq!(own, ["b1"]);

  let every: Vec<String> = page(&ran, "1", "limit=100")
    .await
    .iter()
    .map(|event| event["data"]["noteId"].as_str().expect("an id").to_owned())
    .collect();
  assert_eq!(every, ["a1"]);

  // The service token reads every one.
  let (_, answer) =
    answered(ran.call("GET", "/events?limit=100").header("accept", "application/json")).await;
  assert_eq!(answer["items"].as_array().expect("a page").len(), 2);
}

#[tokio::test]
async fn a_resume_from_before_the_window_is_gone() {
  let (_scratch, ran) = running("gone").await;
  let (status, refusal) = answered(
    ran
      .as_reader("GET", "/events?after=1", "1", "member")
      .header("accept", "application/json"),
  )
  .await;
  assert_eq!(status, StatusCode::GONE);
  assert_eq!(refusal["code"], "gone");
}

#[tokio::test]
async fn a_live_stream_carries_what_comes_after_it_opens() {
  let (_scratch, ran) = running("live").await;
  let response = ran.as_reader("GET", "/events", "1", "member").send().await.expect("the stream opens");
  assert_eq!(response.status(), StatusCode::OK);
  assert!(
    response.headers()["content-type"]
      .to_str()
      .expect("a type")
      .starts_with("text/event-stream"),
    "the answer is a stream"
  );

  let doc = sample_doc(1);
  answered(ran.as_reader("POST", "/notes", "1", "member").json(&note_body("late", "Late", &doc))).await;

  let mut bytes = response.bytes_stream();
  let mut seen = String::new();
  while !seen.contains("event: note.saved") || !seen.contains("\"noteId\":\"late\"") {
    let chunk = bytes.next().await.expect("the stream carries the event").expect("the chunk arrives");
    seen.push_str(&String::from_utf8_lossy(&chunk));
  }
  assert!(seen.contains("id:"), "the event carries its number");
}

/// The person the stand-in account service holds no name for.
const UNNAMED: &str = "404";

/// What a stand-in account service saw of a relation call: the credential and the relation named.
type Seen = (String, Value);

/// A stand-in account service answering `POST /relations/check` as `allowed` says and taking `PUT /relations`.
struct Relations {
  address: String,
  allowed: Arc<AtomicBool>,
  checked: Arc<Mutex<Vec<Seen>>>,
  written: mpsc::UnboundedReceiver<Seen>,
  task: tokio::task::JoinHandle<()>,
}

#[derive(Clone)]
struct Double {
  allowed: Arc<AtomicBool>,
  checked: Arc<Mutex<Vec<Seen>>>,
  written: mpsc::UnboundedSender<Seen>,
}

async fn relations(allowed: bool) -> Relations {
  let allowed = Arc::new(AtomicBool::new(allowed));
  let checked: Arc<Mutex<Vec<Seen>>> = Arc::default();
  let (written, receiver) = mpsc::unbounded_channel();
  let double = Double {
    allowed: allowed.clone(),
    checked: checked.clone(),
    written,
  };
  let credential = |headers: &HeaderMap| {
    headers
      .get("authorization")
      .and_then(|value| value.to_str().ok())
      .unwrap_or("")
      .to_owned()
  };
  let app = Router::new()
    .route(
      "/relations/check",
      post(
        move |State(double): State<Double>, headers: HeaderMap, Json(ask): Json<Value>| async move {
          double.checked.lock().expect("the record").push((credential(&headers), ask));
          Json(json!({ "allowed": double.allowed.load(Ordering::SeqCst) }))
        },
      ),
    )
    .route(
      "/relations",
      put(
        move |State(double): State<Double>, headers: HeaderMap, Json(ask): Json<Value>| async move {
          let named = ask["subject"] != format!("user:{UNNAMED}");
          let _ = double.written.send((credential(&headers), ask));
          if named { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND }
        },
      ),
    )
    .with_state(double);
  let (listener, address) = held_port().await;
  let task = tokio::spawn(async move {
    let _ = axum::serve(listener, app).await;
  });
  Relations {
    address: format!("http://{address}"),
    allowed,
    checked,
    written: receiver,
    task,
  }
}

async fn running_with(name: &str, accounts: &str) -> (Scratch, Ran) {
  let scratch = Scratch::make(name);
  let (listener, listen) = held_port().await;
  let mut own = settings(&scratch, listen);
  own.accounts.address = accounts.to_owned();
  own.accounts.token = "accounts-token".to_owned();
  (scratch, Ran::start(own, listener).await)
}

/// The console's own read of the stream, naming no reader and no role.
async fn console_page(ran: &Ran) -> (StatusCode, Value) {
  answered(ran.as_console("GET", "/events?limit=100").header("accept", "application/json")).await
}

#[tokio::test]
async fn the_console_reads_every_event_where_the_relation_says_root_views_the_stream() {
  let accounts = relations(true).await;
  let (_scratch, ran) = running_with("root-views", &accounts.address).await;
  let doc = sample_doc(1);
  answered(ran.as_reader("POST", "/notes", "1", "member").json(&note_body("a1", "One", &doc))).await;
  answered(ran.as_reader("POST", "/notes", "9", "member").json(&note_body("b1", "Nine", &doc))).await;

  let (status, answer) = console_page(&ran).await;
  assert_eq!(status, StatusCode::OK, "{answer}");
  assert_eq!(answer["items"].as_array().expect("a page").len(), 2, "every account's event");
  assert_eq!(
    accounts.checked.lock().expect("the record").first(),
    Some(&(
      "Bearer accounts-token".to_owned(),
      json!({ "subject": "system:root", "relation": "viewer", "object": "note/stream:events" })
    ))
  );

  accounts.allowed.store(false, Ordering::SeqCst);
  let (status, answer) = console_page(&ran).await;
  assert_eq!(
    (status, answer["code"].as_str()),
    (StatusCode::FORBIDDEN, Some("forbidden")),
    "{answer}"
  );
  accounts.task.abort();
}

#[tokio::test]
async fn a_role_claimed_in_a_header_opens_nothing_the_relation_does_not() {
  let accounts = relations(false).await;
  let (_scratch, ran) = running_with("role-claim", &accounts.address).await;

  let (status, _) = answered(
    ran
      .as_console("GET", "/events?limit=100")
      .header("owner-role", "administrator")
      .header("accept", "application/json"),
  )
  .await;
  assert_eq!(status, StatusCode::FORBIDDEN);
  accounts.task.abort();
}

#[tokio::test]
async fn with_no_account_service_the_consoles_own_read_is_refused() {
  let scratch = Scratch::make("no-accounts");
  let (listener, listen) = held_port().await;
  let ran = Ran::start(settings(&scratch, listen), listener).await;
  let (status, _) = console_page(&ran).await;
  assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn an_account_service_that_does_not_answer_refuses_the_consoles_own_read() {
  let accounts = relations(true).await;
  let (_scratch, ran) = running_with("accounts-down", &accounts.address).await;
  accounts.task.abort();
  let _ = accounts.task.await;

  let (status, _) = console_page(&ran).await;
  assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_service_writes_root_as_owner_of_its_stream_when_it_starts() {
  let mut accounts = relations(true).await;
  let (_scratch, _ran) = running_with("writes-root", &accounts.address).await;

  let written = accounts.written.recv().await.expect("the tuple is written");
  assert_eq!(
    written,
    (
      "Bearer accounts-token".to_owned(),
      json!({ "subject": "system:root", "relation": "owner", "object": "note/stream:events" })
    )
  );
  accounts.task.abort();
}

#[tokio::test]
async fn a_keyed_read_is_judged_by_its_key_alone_whatever_role_it_claims() {
  let accounts = relations(true).await;
  let (_scratch, ran) = running_with("keyed-read", &accounts.address).await;
  let doc = sample_doc(1);
  answered(ran.as_reader("POST", "/notes", "1", "member").json(&note_body("a1", "One", &doc))).await;
  answered(ran.as_reader("POST", "/notes", "9", "member").json(&note_body("b1", "Nine", &doc))).await;

  for role in ["administrator", "guest", ""] {
    let (status, answer) = answered(
      ran
        .as_reader("GET", "/events?limit=100", "9", role)
        .header("accept", "application/json"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let ids: Vec<&str> = answer["items"]
      .as_array()
      .expect("a page")
      .iter()
      .map(|event| event["data"]["noteId"].as_str().expect("an id"))
      .collect();
    assert_eq!(ids, ["b1"], "role {role:?} opens nothing of another account");
  }

  // Where the platform views the stream, a blank key is no reader and still opens none of it.
  for key in ["", "   "] {
    let (status, answer) = answered(
      ran
        .as_reader("GET", "/events?limit=100", key, "administrator")
        .header("accept", "application/json"),
    )
    .await;
    assert_eq!(
      (status, answer["code"].as_str()),
      (StatusCode::FORBIDDEN, Some("forbidden")),
      "key {key:?}: {answer}"
    );
  }
  accounts.task.abort();
}

/// A keyed read of the stream through the console, with the role it claims.
async fn keyed_page(ran: &Ran, key: &str, role: &str) -> (StatusCode, Value) {
  answered(
    ran
      .as_reader("GET", "/events?limit=100", key, role)
      .header("accept", "application/json"),
  )
  .await
}

#[tokio::test]
async fn a_keyed_read_is_refused_to_a_key_the_account_service_names_no_relation_for() {
  let accounts = relations(true).await;
  let (_scratch, ran) = running_with("unnamed-key", &accounts.address).await;
  for key in [UNNAMED, "not-an-account"] {
    for role in ["administrator", "member"] {
      let (status, answer) = keyed_page(&ran, key, role).await;
      assert_eq!(
        (status, answer["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("forbidden")),
        "key {key:?} as {role:?}: {answer}"
      );
    }
  }

  accounts.allowed.store(false, Ordering::SeqCst);
  let (status, answer) = keyed_page(&ran, "9", "administrator").await;
  assert_eq!(
    (status, answer["code"].as_str()),
    (StatusCode::FORBIDDEN, Some("forbidden")),
    "a person who owns nothing: {answer}"
  );
  accounts.task.abort();
}

#[tokio::test]
async fn a_keyed_read_is_refused_while_the_account_service_does_not_answer_or_is_not_named() {
  let accounts = relations(true).await;
  let (_scratch, ran) = running_with("keyed-down", &accounts.address).await;
  accounts.task.abort();
  let _ = accounts.task.await;
  let (status, answer) = keyed_page(&ran, "9", "member").await;
  assert_eq!(
    (status, answer["code"].as_str()),
    (StatusCode::FORBIDDEN, Some("forbidden")),
    "{answer}"
  );

  let scratch = Scratch::make("keyed-unnamed-service");
  let (listener, listen) = held_port().await;
  let ran = Ran::start(settings(&scratch, listen), listener).await;
  let (status, answer) = keyed_page(&ran, "9", "member").await;
  assert_eq!(
    (status, answer["code"].as_str()),
    (StatusCode::FORBIDDEN, Some("forbidden")),
    "{answer}"
  );
}

#[tokio::test]
async fn a_keyed_read_asks_whether_the_person_owns_their_own_realm() {
  let mut accounts = relations(true).await;
  let (_scratch, ran) = running_with("keyed-asks", &accounts.address).await;
  let doc = sample_doc(1);
  answered(ran.as_reader("POST", "/notes", "9", "member").json(&note_body("b1", "Nine", &doc))).await;

  let (status, answer) = keyed_page(&ran, "9", "member").await;
  assert_eq!(status, StatusCode::OK, "{answer}");
  assert_eq!(answer["items"].as_array().expect("a page").len(), 1);

  let own = (
    "Bearer accounts-token".to_owned(),
    json!({ "subject": "user:9", "relation": "owner", "object": "note/account:9" }),
  );
  let mut written = Vec::new();
  while let Ok(tuple) = accounts.written.try_recv() {
    written.push(tuple);
  }
  assert!(written.contains(&own), "the person's own realm is written first: {written:?}");
  assert!(accounts.checked.lock().expect("the record").contains(&own), "and then asked");
  accounts.task.abort();
}

#[tokio::test]
async fn a_last_event_id_that_is_no_event_number_is_refused() {
  let accounts = relations(true).await;
  let (_scratch, ran) = running_with("bad-resume", &accounts.address).await;
  for given in ["latest", "12x"] {
    let (status, refusal) = answered(
      ran
        .as_reader("GET", "/events", "1", "member")
        .header("accept", "application/json")
        .header("last-event-id", given),
    )
    .await;
    assert_eq!((status, &refusal["code"]), (StatusCode::BAD_REQUEST, &json!("bad-request")), "{given}");
  }
  accounts.task.abort();
}
