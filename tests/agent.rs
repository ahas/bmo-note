//! The Agent (`docs/api.md`, 「Agent」): an ask over a passage or the whole note, answered by an agent of the
//! note-assistant role under the reader's own account, through a stand-in agency in this process that records
//! every call it is made: the account's agent stood where it holds none, the slot asked under a supervisor
//! filed under the reader's account — or, for a platform administrator, under the supervisor the settings name, in the account agency files
//! that supervisor under and never in one read off its name — a session on agency's plain line with the unit's
//! instructions and no tool, one turn, and everything given back; and a talk's next round carried into the session
//! its last round answered on, handed only what changed.

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use serde_json::{Value, json};

use crate::standin::{KEY_AGENCY, KEY_OWN, KEY_WEB, keyed_settings, stand_designed};
use crate::support::{Ran, Scratch, answered, held_port, settings};

const OWNER: &str = "7";
const EDITOR: &str = "8";
const READER: &str = "9";
const AGENCY_TOKEN: &str = "agency-token";
const ANSWER: &str = "```\nThe line, made better\n```";
const HARNESS_SESSION: &str = "the-agents-own-session";
const OWNER_SUPERVISOR: &str = "desk-7";
const EDITOR_SUPERVISOR: &str = "desk-8";

/// One call the stand-in agency was made: its method, its path with its query, and its body.
#[derive(Clone, Debug)]
struct Made {
  method: String,
  path: String,
  body: Value,
}

/// What the stand-in agency holds: the calls it was made, the agents of the role, the supervisors it has filed,
/// and the account its next slot stands under where a test sets one apart from the asker's own.
#[derive(Default)]
struct Held {
  made: Vec<Made>,
  agents: Vec<Value>,
  supervisors: Vec<Value>,
  account_of_slot: Option<Option<String>>,
  /// The bearer of every call, in order, and whether the note's own key is taken as the token is.
  bearers: Vec<String>,
  takes_key: bool,
  /// The part of an answer the stand-in leaves out: `items` of the role's agents, or the `state` of a slot.
  lacks: Option<&'static str>,
  /// The words the stand-in's turn answers with where a test sets them apart from `ANSWER`.
  said: Option<&'static str>,
}

impl Held {
  /// The account a slot asked under `askedBy` stands under, as agency files it: the owning account of the
  /// supervisor filed there, and none where an organisation unit files it, it stands under nobody, or this
  /// stand-in holds no row for the name.
  fn stands_under(&self, asked_by: &str) -> Option<String> {
    let row = self.supervisors.iter().find(|row| row["name"].as_str() == Some(asked_by))?;
    row["ownerAccount"].as_i64().map(|account| account.to_string())
  }
}

type Shared = Arc<Mutex<Held>>;

async fn agency(State(held): State<Shared>, request: Request) -> Response {
  let method = request.method().to_string();
  let path = request.uri().path_and_query().map(|path| path.to_string()).unwrap_or_default();
  let bearer = request
    .headers()
    .get("authorization")
    .and_then(|value| value.to_str().ok())
    .and_then(|value| value.strip_prefix("Bearer "))
    .unwrap_or_default()
    .to_owned();
  let bytes = axum::body::to_bytes(request.into_body(), usize::MAX).await.unwrap_or_default();
  let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
  let mut held = held.lock().unwrap();
  held.bearers.push(bearer.clone());
  if bearer != AGENCY_TOKEN && !(held.takes_key && bearer == KEY_OWN) {
    return (StatusCode::UNAUTHORIZED, Json(json!({ "code": "unauthorized" }))).into_response();
  }
  held.made.push(Made {
    method: method.clone(),
    path: path.clone(),
    body: body.clone(),
  });
  let route = path.split('?').next().unwrap_or_default().to_owned();
  let answer = match (method.as_str(), route.as_str()) {
    ("GET", "/role-agents") if held.lacks == Some("items") => json!({ "agents": held.agents }),
    ("GET", "/role-agents") => json!({ "items": held.agents }),
    ("POST", "/role-agents") => {
      // Agency takes a seat's account as a number or a text of digits, and keeps and answers it as a number.
      let mut row = body;
      if let Some(named) = row["ownerAccount"].as_str() {
        row["ownerAccount"] = json!(named.parse::<i64>().ok());
      }
      held.agents.push(row.clone());
      row
    }
    // The supervisors of the account the query names.
    ("GET", "/supervisors") => {
      let url = reqwest::Url::parse(&format!("http://stand-in{path}")).expect("a path");
      let account = url.query_pairs().find(|(name, _)| name == "ownerAccount").map(|(_, value)| value);
      let account = account.and_then(|account| account.parse::<i64>().ok());
      let items: Vec<&Value> =
        held.supervisors.iter().filter(|row| row["ownerAccount"].as_i64() == account).collect();
      json!({ "items": items })
    }
    // The registration agency holds for one supervisor, answered as its own route answers it.
    ("GET", named) if named.starts_with("/supervisors/") => {
      let name = named.trim_start_matches("/supervisors/");
      match held.supervisors.iter().find(|row| row["name"].as_str() == Some(name)) {
        Some(row) => row.clone(),
        None => return (StatusCode::NOT_FOUND, Json(json!({ "code": "not-found" }))).into_response(),
      }
    }
    ("POST", "/slot-requests") => {
      let asked_by = body["askedBy"].as_str().unwrap_or_default().to_owned();
      let account = held.account_of_slot.clone().unwrap_or_else(|| held.stands_under(&asked_by));
      match held.lacks {
        Some("state") => json!({ "token": "slot-1", "account": account }),
        _ => json!({ "token": "slot-1", "state": "waiting", "account": account }),
      }
    }
    ("PATCH", "/slot-requests/slot-1") => json!({ "state": "active", "request": { "token": "slot-1" } }),
    ("DELETE", "/slot-requests") => {
      json!({ "cancelled": 0, "released": 1, "reservations": 0, "sessionsEnded": [] })
    }
    ("POST", "/sessions") => json!({ "id": "note-assistant@run:1" }),
    ("POST", "/sessions/note-assistant@run:1/messages") => {
      let end = json!({ "outcome": "answered", "answer": held.said.unwrap_or(ANSWER), "reply": { "sessionId": HARNESS_SESSION } });
      return (StatusCode::CREATED, Json(end)).into_response();
    }
    _ => return (StatusCode::NOT_FOUND, Json(json!({ "code": "no-route" }))).into_response(),
  };
  Json(answer).into_response()
}

/// The stand-in agency, answering until the test ends, and its address.
async fn stand_in(held: Shared) -> String {
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port is free");
  let address = format!("http://{}", listener.local_addr().expect("an address"));
  let app = Router::new().fallback(agency).with_state(held);
  tokio::spawn(async move {
    let _ = axum::serve(listener, app).await;
  });
  address
}

/// The role's agent of no account, as agency's policy seeds it.
fn shared_agent() -> Value {
  json!({
    "name": "note-assistant-01",
    "role": "note-assistant",
    "ownerAccount": null,
    "provider": "claude-code",
    "model": "claude-opus-5-5",
    "effort": "medium",
    "thinking": "on",
    "enabled": true,
    "sessions": "fresh",
  })
}

/// The service with the stand-in agency named, the owner's note `n1` shared with an editor and a reader, and no
/// supervisor named for an administrator's ask.
async fn ground(name: &str, agency_named: bool) -> (Scratch, Ran, Shared) {
  ground_under(name, agency_named, "").await
}

/// The same service with `[agent] supervisor` set to `supervisor`.
async fn ground_under(name: &str, agency_named: bool, supervisor: &str) -> (Scratch, Ran, Shared) {
  ground_over(name, agency_named, supervisor, None).await
}

/// The same service naming the account service at `accounts`, where one is given, and holding its own key.
async fn ground_over(
  name: &str,
  agency_named: bool,
  supervisor: &str,
  accounts: Option<&str>,
) -> (Scratch, Ran, Shared) {
  let scratch = Scratch::make(name);
  let held: Shared = Arc::new(Mutex::new(Held {
    agents: vec![shared_agent()],
    supervisors: [(OWNER_SUPERVISOR, OWNER), (EDITOR_SUPERVISOR, EDITOR)]
      .map(|(name, account)| filed(name, Some(account.parse().expect("an account's key")), None))
      .into(),
    ..Held::default()
  }));
  let (listener, listen) = held_port().await;
  let mut own = match accounts {
    Some(accounts) => keyed_settings(&scratch, listen, accounts),
    None => settings(&scratch, listen),
  };
  if agency_named {
    own.agent.address = stand_in(Arc::clone(&held)).await;
  }
  own.agent.supervisor = supervisor.to_owned();
  let token = scratch.join("agency.token");
  std::fs::write(&token, format!("{AGENCY_TOKEN}\n")).expect("the token is written");
  own.agent.token_file = token;
  let ran = Ran::start(own, listener).await;
  let doc = json!({ "type": "doc", "content": [
    { "type": "title", "content": [{ "type": "text", "text": "Plans" }] },
    { "type": "paragraph", "content": [{ "type": "text", "text": "The line" }] }
  ] });
  let (status, _) = answered(
    ran
      .as_reader("POST", "/notes", OWNER, "member")
      .json(&json!({ "id": "n1", "doc": doc })),
  )
  .await;
  assert_eq!(status, StatusCode::CREATED);
  for (user, permission) in [(EDITOR, "edit"), (READER, "read")] {
    let (status, _) = answered(
      ran
        .as_reader("POST", "/notes/n1/members", OWNER, "member")
        .json(&json!({ "users": [user], "permission": permission })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
  }
  (scratch, ran, held)
}

fn passage() -> Value {
  json!({ "mode": "passage", "lines": ["The line"], "instruction": "Make it better", "turns": [] })
}

fn made(held: &Shared) -> Vec<Made> {
  held.lock().unwrap().made.clone()
}

#[tokio::test]
async fn a_members_ask_runs_on_an_agent_of_their_own_account_and_gives_everything_back() {
  let (_scratch, ran, held) = ground("member", true).await;

  let (status, answer) =
    answered(ran.as_reader("POST", "/notes/n1/agent", OWNER, "member").json(&passage())).await;
  assert_eq!(status, StatusCode::OK, "{answer}");
  assert_eq!(answer, json!({ "answer": ANSWER }));

  let made = made(&held);
  let steps: Vec<String> = made
    .iter()
    .map(|call| format!("{} {}", call.method, call.path.split('?').next().unwrap()))
    .collect();
  assert_eq!(
    steps,
    [
      "GET /supervisors",
      "GET /role-agents",
      "POST /role-agents",
      "POST /slot-requests",
      "PATCH /slot-requests/slot-1",
      "POST /sessions",
      "POST /sessions/note-assistant@run:1/messages",
      "DELETE /slot-requests"
    ]
  );

  // The account's own agent, on the road of the role's agent of no account.
  let added = &made[2].body;
  assert_eq!(
    (
      &added["role"],
      &added["ownerAccount"],
      &added["provider"],
      &added["model"],
      &added["effort"]
    ),
    (
      &json!("note-assistant"),
      &json!(OWNER),
      &json!("claude-code"),
      &json!("claude-opus-5-5"),
      &json!("medium")
    )
  );

  // The slot under the reader's supervisor, the session with the unit's instructions and no tool.
  assert_eq!(made[0].path, format!("/supervisors?ownerAccount={OWNER}"));
  assert_eq!(made[3].body["askedBy"], json!(OWNER_SUPERVISOR));
  assert_eq!(made[3].body["role"], json!("note-assistant"));
  let session = &made[5].body;
  assert_eq!(
    (&session["slot"], &session["line"], &session["toolsAllowed"]),
    (&json!("slot-1"), &json!("plain"), &json!([]))
  );
  assert_eq!(
    session["systemPrompt"],
    json!(bmo_note::agent::instructions(bmo_note::agent::Mode::Passage))
  );

  // The turn hands the note, the passage and the instruction, and starts afresh.
  let turn = &made[6].body;
  let prompt: Value =
    serde_json::from_str(turn["prompt"].as_str().expect("a prompt")).expect("the prompt is JSON");
  assert_eq!(
    (&prompt["noteId"], &prompt["title"], &prompt["lines"], &prompt["instruction"]),
    (&json!("n1"), &json!("Plans"), &json!("The line"), &json!("Make it better"))
  );
  assert_eq!(turn["resume"], json!({ "kind": "fresh" }));

  // Everything the ask held is given back by its owner, the one its slot was asked under.
  let owner = made[3].body["owner"].as_str().expect("an owner");
  assert_eq!(made[7].path, format!("/slot-requests?owner={owner}"));

  // A second ask finds the account's agent standing and adds none.
  let (status, _) =
    answered(ran.as_reader("POST", "/notes/n1/agent", OWNER, "member").json(&passage())).await;
  assert_eq!(status, StatusCode::OK);
  let added = held
    .lock()
    .unwrap()
    .made
    .iter()
    .filter(|call| call.method == "POST" && call.path == "/role-agents")
    .count();
  assert_eq!(added, 1);
}

#[tokio::test]
async fn an_account_holding_its_agent_is_given_no_other() {
  let (_scratch, ran, held) = ground("standing", true).await;
  let mut own = shared_agent();
  own["ownerAccount"] = json!(OWNER.parse::<i64>().expect("an account's key"));
  held.lock().unwrap().agents = vec![own];

  let (status, answer) =
    answered(ran.as_reader("POST", "/notes/n1/agent", OWNER, "member").json(&passage())).await;
  assert_eq!(status, StatusCode::OK, "{answer}");
  assert!(made(&held).iter().all(|call| call.method != "POST" || call.path != "/role-agents"));
}

/// An account of its own, which the stand-in files the supervisor under and which no console caller of these
/// tests signs in as: agency's own read of a supervisor answers the account as a number.
const BUREAU_OWNER: i64 = 12;

/// One supervisor's registration, as agency's own read of it answers it: its owning account and its
/// organisation unit, each a number where it stands and null where it names none.
fn filed(name: &str, owner_account: Option<i64>, owner_unit: Option<i64>) -> Value {
  json!({
    "name": name,
    "label": "The note bureau",
    "ownerAccount": owner_account,
    "ownerUnit": owner_unit,
  })
}

/// Files `row` with the stand-in agency.
fn register(held: &Shared, row: Value) {
  held.lock().unwrap().supervisors.push(row);
}

const BUREAU: &str = "note-bureau";

#[tokio::test]
async fn an_editing_member_asks_under_their_own_supervisor_and_account() {
  let (_scratch, ran, held) = ground("accounts", true).await;

  let (status, _) = answered(
    ran
      .as_reader("POST", &format!("/notes/n1/agent?owner={OWNER}"), EDITOR, "member")
      .json(&passage()),
  )
  .await;
  assert_eq!(status, StatusCode::OK);
  let slot = made(&held)
    .into_iter()
    .find(|call| call.path == "/slot-requests")
    .expect("a slot was asked");
  assert_eq!(slot.body["askedBy"], json!(EDITOR_SUPERVISOR));
  let read = made(&held).into_iter().next().expect("the account's supervisors were listed");
  assert_eq!(
    read.path,
    format!("/supervisors?ownerAccount={EDITOR}"),
    "the supervisor is one of the caller's own account, never the note owner's"
  );
}

#[tokio::test]
async fn the_administrator_asks_under_the_supervisor_the_settings_name_and_the_account_it_is_filed_under() {
  // A supervisor whose name says nothing of its owner, filed under an account no caller here signs in as: only
  // agency's filing of it decides the seat. Were the caller's own account taken, the slot would come back under
  // another account and the ask be given back unused.
  let (_scratch, ran, held) = ground_under("administrator", true, BUREAU).await;
  register(&held, filed(BUREAU, Some(BUREAU_OWNER), None));

  let (status, answer) =
    answered(ran.as_reader("POST", "/notes/n1/agent", OWNER, "administrator").json(&passage())).await;
  assert_eq!(status, StatusCode::OK, "{answer}");

  let made = made(&held);
  let steps: Vec<&str> = made.iter().map(|call| call.path.split('?').next().unwrap()).collect();
  assert_eq!(
    steps.join(" "),
    format!(
      "/supervisors/{BUREAU} /role-agents /role-agents /slot-requests /slot-requests/slot-1 /sessions \
       /sessions/note-assistant@run:1/messages /slot-requests"
    ),
    "the registration is read first, then the seat stood, then the ask made: {steps:?}"
  );
  // The seat is the supervisor's own account, not the administrator's: the role's agent stood there, and the
  // slot named the supervisor rather than a person.
  let stood = made.iter().find(|call| call.method == "POST").expect("an agent of the role was stood");
  let seat = BUREAU_OWNER.to_string();
  assert_eq!(
    (stood.path.as_str(), stood.body["ownerAccount"].as_str()),
    ("/role-agents", Some(seat.as_str())),
    "the seat is the supervisor's own account, never the administrator's"
  );
  let slot = made.iter().find(|call| call.path == "/slot-requests").expect("a slot was asked");
  assert_eq!(slot.body["askedBy"], json!(BUREAU));
  assert_eq!(slot.body.get("account"), None, "the account is never the caller's to name");
}

#[tokio::test]
async fn an_administrators_ask_under_a_supervisor_of_a_unit_runs_on_the_units_pool() {
  let (_scratch, ran, held) = ground_under("unit", true, BUREAU).await;
  register(&held, filed(BUREAU, None, Some(4)));

  let (status, answer) =
    answered(ran.as_reader("POST", "/notes/n1/agent", OWNER, "administrator").json(&passage())).await;
  assert_eq!(status, StatusCode::OK, "{answer}");

  let made = made(&held);
  let slot = made.iter().find(|call| call.path == "/slot-requests").expect("a slot was asked");
  assert_eq!(
    slot.body["askedBy"],
    json!(BUREAU),
    "the unit's supervisor asks, and no account stands behind it"
  );
  assert!(
    made.iter().all(|call| call.path.split('?').next() != Some("/role-agents")),
    "a unit's pool answers, so no account is given an agent of the role"
  );
  assert!(made.iter().any(|call| call.path.ends_with("/messages")), "the turn runs all the same");
}

#[tokio::test]
async fn a_supervisor_filed_under_neither_account_nor_unit_answers_nothing() {
  for (name, row) in [("gone", None), ("nobody", Some(filed(BUREAU, None, None)))] {
    let (_scratch, ran, held) = ground_under(name, true, BUREAU).await;
    if let Some(row) = row {
      register(&held, row);
    }

    let (status, answer) =
      answered(ran.as_reader("POST", "/notes/n1/agent", OWNER, "administrator").json(&passage())).await;
    assert_eq!(
      (status, &answer["code"]),
      (StatusCode::SERVICE_UNAVAILABLE, &json!("no-agent")),
      "{name}: {answer}"
    );
    // Agency admits a slot of such a supervisor and refuses only the turn on it: nothing is asked for one.
    let made = made(&held);
    assert_eq!(made.len(), 1, "only the read of the registration was made: {made:?}");
    assert_eq!(made[0].path, format!("/supervisors/{BUREAU}"));
  }
}

#[tokio::test]
async fn an_administrators_ask_without_a_named_supervisor_runs_on_one_of_his_own() {
  let (_scratch, ran, held) = ground_under("unnamed-supervisor", true, "").await;

  let (status, answer) =
    answered(ran.as_reader("POST", "/notes/n1/agent", OWNER, "administrator").json(&passage())).await;
  assert_eq!(status, StatusCode::OK, "{answer}");

  // The setting names no supervisor, so the administrator is a reader as any other.
  let made = made(&held);
  assert_eq!(made[0].path, format!("/supervisors?ownerAccount={OWNER}"), "{made:?}");
  assert_eq!(
    made[1].path, "/role-agents?role=note-assistant",
    "the seat is stood under his own account"
  );
  let slot = made.iter().find(|call| call.path == "/slot-requests").expect("a slot was asked");
  assert_eq!(slot.body["askedBy"], json!(OWNER_SUPERVISOR));
}

#[tokio::test]
async fn an_account_whose_supervisor_is_not_named_after_its_key_is_answered() {
  let (_scratch, ran, held) = ground("own-name", true).await;
  held.lock().unwrap().supervisors = vec![filed("bmo", Some(7), None)];

  let (status, answer) =
    answered(ran.as_reader("POST", "/notes/n1/agent", OWNER, "member").json(&passage())).await;
  assert_eq!(status, StatusCode::OK, "{answer}");
  let slot = made(&held).into_iter().find(|call| call.path == "/slot-requests").expect("a slot");
  assert_eq!(slot.body["askedBy"], json!("bmo"));
}

#[tokio::test]
async fn an_account_of_two_supervisors_asks_under_the_first_by_name() {
  let (_scratch, ran, held) = ground("two-names", true).await;
  held.lock().unwrap().supervisors = vec![filed("kakia-chat", Some(7), None), filed("bmo", Some(7), None)];

  let (status, answer) =
    answered(ran.as_reader("POST", "/notes/n1/agent", OWNER, "member").json(&passage())).await;
  assert_eq!(status, StatusCode::OK, "{answer}");
  let slot = made(&held).into_iter().find(|call| call.path == "/slot-requests").expect("a slot");
  assert_eq!(slot.body["askedBy"], json!("bmo"));
}

#[tokio::test]
async fn an_account_of_no_supervisor_answers_no_agent_and_nothing_is_asked_for() {
  let (_scratch, ran, held) = ground("no-supervisor", true).await;
  held.lock().unwrap().supervisors.clear();

  let (status, answer) =
    answered(ran.as_reader("POST", "/notes/n1/agent", OWNER, "member").json(&passage())).await;
  assert_eq!(
    (status, &answer["code"]),
    (StatusCode::SERVICE_UNAVAILABLE, &json!("no-agent")),
    "{answer}"
  );
  let made = made(&held);
  assert_eq!(made.len(), 1, "only the list of the account's supervisors was read: {made:?}");
}

#[tokio::test]
async fn a_whole_notes_ask_opens_on_the_notes_own_instructions() {
  let (_scratch, ran, held) = ground("note", true).await;
  let ask = json!({
    "mode": "note",
    "lines": ["The line"],
    "instruction": "Add a second line",
    "turns": [{ "owner": true, "text": "Earlier" }, { "owner": false, "text": "Done" }]
  });

  let (status, _) = answered(ran.as_reader("POST", "/notes/n1/agent", OWNER, "member").json(&ask)).await;
  assert_eq!(status, StatusCode::OK);
  let made = made(&held);
  let session = made.iter().find(|call| call.path == "/sessions").expect("a session was started");
  assert_eq!(
    session.body["systemPrompt"],
    json!(bmo_note::agent::instructions(bmo_note::agent::Mode::Note))
  );
  let turn = made.iter().find(|call| call.path.ends_with("/messages")).expect("a turn was sent");
  let prompt: Value = serde_json::from_str(turn.body["prompt"].as_str().unwrap()).unwrap();
  assert_eq!(
    prompt["rounds"],
    json!([{ "by": "person", "text": "Earlier" }, { "by": "assistant", "text": "Done" }])
  );
}

#[tokio::test]
async fn a_reader_who_writes_nothing_is_refused_and_agency_is_never_asked() {
  let (_scratch, ran, held) = ground("reader", true).await;

  let (status, answer) = answered(
    ran
      .as_reader("POST", &format!("/notes/n1/agent?owner={OWNER}"), READER, "member")
      .json(&passage()),
  )
  .await;
  assert_eq!((status, &answer["code"]), (StatusCode::FORBIDDEN, &json!("forbidden")));

  let (status, answer) =
    answered(ran.as_reader("POST", "/notes/n1/agent", READER, "member").json(&passage())).await;
  assert_eq!(
    (status, &answer["code"]),
    (StatusCode::NOT_FOUND, &json!("not-found")),
    "the reader holds no note n1"
  );

  let (status, answer) = answered(
    ran
      .as_reader("POST", "/notes/n1/agent", OWNER, "member")
      .json(&json!({ "mode": "passage", "lines": [], "instruction": "  " })),
  )
  .await;
  assert_eq!((status, &answer["code"]), (StatusCode::BAD_REQUEST, &json!("bad-request")));
  assert!(made(&held).is_empty());
}

#[tokio::test]
async fn no_agency_named_answers_no_agent_and_a_slot_of_another_account_is_given_back_unused() {
  let (_scratch, ran, _held) = ground("unnamed", false).await;
  let (status, answer) =
    answered(ran.as_reader("POST", "/notes/n1/agent", OWNER, "member").json(&passage())).await;
  assert_eq!((status, &answer["code"]), (StatusCode::SERVICE_UNAVAILABLE, &json!("no-agent")));

  let (_scratch, ran, held) = ground("foreign", true).await;
  held.lock().unwrap().account_of_slot = Some(None);
  let (status, answer) =
    answered(ran.as_reader("POST", "/notes/n1/agent", OWNER, "member").json(&passage())).await;
  assert_eq!((status, &answer["code"]), (StatusCode::BAD_GATEWAY, &json!("unanswered")));
  let made = made(&held);
  assert!(
    made.iter().all(|call| call.path != "/sessions"),
    "no session runs on another account's seat"
  );
  assert_eq!(made.last().map(|call| call.method.as_str()), Some("DELETE"));
}

#[tokio::test]
async fn an_agency_answer_that_lacks_what_the_ask_needs_is_unanswered_naming_it_and_given_back() {
  for (lacks, said) in [("items", "no list of items"), ("state", "no state")] {
    let (_scratch, ran, held) = ground(lacks, true).await;
    held.lock().unwrap().lacks = Some(lacks);
    let (status, answer) =
      answered(ran.as_reader("POST", "/notes/n1/agent", OWNER, "member").json(&passage())).await;
    assert_eq!(
      (status, &answer["code"]),
      (StatusCode::BAD_GATEWAY, &json!("unanswered")),
      "{lacks}: {answer}"
    );
    let error = answer["error"].as_str().expect("an error sentence");
    assert!(error.contains(said), "{lacks}: the sentence names what is missing: {error}");
    let made = made(&held);
    assert!(made.iter().all(|call| call.path != "/sessions"), "{lacks}: no session ran");
  }
}

#[tokio::test]
async fn an_answer_whose_fence_never_closes_is_unanswered_naming_the_note_and_given_back() {
  let (_scratch, ran, held) = ground("unclosed", true).await;
  held.lock().unwrap().said = Some("Here it is:\n```\nThe line, cut off");
  for body in [passage(), round(&["The line"], "Make it better", "talk-1")] {
    let (status, answer) =
      answered(ran.as_reader("POST", "/notes/n1/agent", OWNER, "member").json(&body)).await;
    assert_eq!((status, &answer["code"]), (StatusCode::BAD_GATEWAY, &json!("unanswered")), "{answer}");
    let error = answer["error"].as_str().expect("an error sentence");
    assert!(
      error.contains("note n1") && error.contains("never closes"),
      "the sentence names the note: {error}"
    );
  }
  assert_eq!(made(&held).last().map(|call| call.method.as_str()), Some("DELETE"));
}

#[tokio::test]
async fn an_answer_with_no_fence_at_all_is_still_a_words_answer() {
  let (_scratch, ran, held) = ground("words", true).await;
  held.lock().unwrap().said = Some("It already reads well; nothing to change.");
  let (status, answer) =
    answered(ran.as_reader("POST", "/notes/n1/agent", OWNER, "member").json(&passage())).await;
  assert_eq!(status, StatusCode::OK, "{answer}");
  assert_eq!(answer["answer"], json!("It already reads well; nothing to change."));
}

fn round(lines: &[&str], instruction: &str, talk: &str) -> Value {
  json!({ "mode": "note", "lines": lines, "instruction": instruction, "turns": [], "talk": talk })
}

// The session start and the turn of the ask made last.
fn last_round(held: &Shared) -> (Value, Value) {
  let made = made(held);
  let session = made.iter().rev().find(|call| call.path == "/sessions").expect("a session").body.clone();
  let turn = made
    .iter()
    .rev()
    .find(|call| call.path.ends_with("/messages"))
    .expect("a turn")
    .body
    .clone();
  (session, turn)
}

#[tokio::test]
async fn a_talks_next_round_goes_on_in_the_session_its_last_round_answered_on() {
  let (_scratch, ran, held) = ground("talk", true).await;
  let ask = |body: Value| answered(ran.as_reader("POST", "/notes/n1/agent", OWNER, "member").json(&body));

  let (status, _) = ask(round(&["The line"], "Make it better", "talk-1")).await;
  assert_eq!(status, StatusCode::OK);
  let (session, turn) = last_round(&held);
  assert!(session.get("continues").is_none(), "a talk's first round opens a session of its own");
  assert_eq!(turn["resume"], json!({ "kind": "fresh" }));

  // The note stands as the answer wrote it: the round hands the instruction alone.
  let mut next = round(&["The line, made better"], "Shorter", "talk-1");
  next["turns"] = json!([{ "owner": true, "text": "Make it better" }, { "owner": false, "text": ANSWER }]);
  let (status, _) = ask(next).await;
  assert_eq!(status, StatusCode::OK);
  let (session, turn) = last_round(&held);
  assert_eq!(session["continues"], json!(HARNESS_SESSION));
  assert_eq!(
    session["systemPrompt"],
    json!(bmo_note::agent::instructions(bmo_note::agent::Mode::Note)),
    "the session opens on the unit's instructions and nothing else"
  );
  let prompt: Value = serde_json::from_str(turn["prompt"].as_str().unwrap()).unwrap();
  assert_eq!(prompt, json!({ "instruction": "Shorter" }));
  assert!(turn.get("resume").is_none(), "{turn}");
  let instead: Value = serde_json::from_str(session["continuesElse"].as_str().unwrap()).unwrap();
  assert_eq!(
    (&instead["lines"], &instead["title"], &instead["rounds"]),
    (
      &json!("The line, made better"),
      &json!("Plans"),
      &json!([{ "by": "person", "text": "Make it better" }, { "by": "assistant", "text": ANSWER }])
    ),
    "where the session cannot be resumed, a new one reads the whole note and the rounds before"
  );

  // The reader changed the note since: the round hands it whole.
  let (status, _) =
    ask(round(&["The line, made better", "A line of the reader's"], "Again", "talk-1")).await;
  assert_eq!(status, StatusCode::OK);
  let prompt: Value = serde_json::from_str(last_round(&held).1["prompt"].as_str().unwrap()).unwrap();
  assert_eq!(
    prompt,
    json!({ "instruction": "Again", "lines": "The line, made better\nA line of the reader's" })
  );

  // Another talk, and another reader's talk of the same name, open sessions of their own.
  let (status, _) = ask(round(&["The line"], "Make it better", "talk-2")).await;
  assert_eq!(status, StatusCode::OK);
  assert!(last_round(&held).0.get("continues").is_none());
  let (status, _) = answered(
    ran
      .as_reader("POST", &format!("/notes/n1/agent?owner={OWNER}"), EDITOR, "member")
      .json(&round(&["The line"], "Make it better", "talk-1")),
  )
  .await;
  assert_eq!(status, StatusCode::OK);
  assert!(last_round(&held).0.get("continues").is_none(), "a talk is the reader's own");
}

#[tokio::test]
async fn two_administrators_asking_under_a_units_supervisor_hold_talks_of_their_own() {
  let (_scratch, ran, held) = ground_under("unit-talk", true, BUREAU).await;
  register(&held, filed(BUREAU, None, Some(4)));
  let ask = |reader: &str, path: &str| {
    answered(ran.as_reader("POST", path, reader, "administrator").json(&round(
      &["The line"],
      "Make it better",
      "talk-1",
    )))
  };

  let (status, _) = ask(OWNER, "/notes/n1/agent").await;
  assert_eq!(status, StatusCode::OK);
  assert!(last_round(&held).0.get("continues").is_none());
  let (status, _) = ask(OWNER, "/notes/n1/agent").await;
  assert_eq!(status, StatusCode::OK);
  assert_eq!(last_round(&held).0["continues"], json!(HARNESS_SESSION), "the same reader goes on");

  let (status, _) = ask(EDITOR, &format!("/notes/n1/agent?owner={OWNER}")).await;
  assert_eq!(status, StatusCode::OK);
  assert!(
    last_round(&held).0.get("continues").is_none(),
    "another administrator under the same supervisor is not given this reader's session"
  );
}

#[tokio::test]
async fn a_talk_is_named_over_the_whole_note_alone() {
  let (_scratch, ran, held) = ground("talk-refused", true).await;
  let mut asked = passage();
  asked["talk"] = json!("talk-1");
  for body in [
    asked,
    round(&["The line"], "Make it better", " "),
    round(&["The line"], "x", &"t".repeat(101)),
  ] {
    let (status, answer) =
      answered(ran.as_reader("POST", "/notes/n1/agent", OWNER, "member").json(&body)).await;
    assert_eq!((status, &answer["code"]), (StatusCode::BAD_REQUEST, &json!("bad-request")), "{body}");
  }
  assert!(made(&held).is_empty());
}

#[test]
fn the_instructions_are_the_note_assistants_alone() {
  for mode in [bmo_note::agent::Mode::Passage, bmo_note::agent::Mode::Note] {
    let text = bmo_note::agent::instructions(mode);
    assert!(text.starts_with("You are the note assistant"), "{text}");
    for foreign in ["BMO", "bmo use", "brain", "harness", "job", "Claude Code"] {
      assert!(!text.contains(foreign), "the instructions hold nothing of the platform's: {foreign}");
    }
  }
}

#[test]
fn a_fenced_answer_reads_as_the_lines_it_wrote_without_its_title_line() {
  use bmo_note::agent::answered_lines;
  assert_eq!(
    answered_lines("Here:\n```\n# Head\n  - item\n```\nDone"),
    Some(vec!["# Head".into(), "  - item".into()])
  );
  assert_eq!(answered_lines("```\n[[title]] New\nA line\n```"), Some(vec!["A line".into()]));
  assert_eq!(answered_lines("No block at all"), None);
  assert_eq!(answered_lines("```\ncut off"), None);
}

#[tokio::test]
async fn an_administrators_role_is_read_from_the_consoles_key_alone() {
  let (accounts, _stood) = stand_designed().await;
  let (_scratch, ran, held) = ground_over("keyed-role", true, BUREAU, Some(&accounts)).await;
  register(&held, filed(BUREAU, Some(BUREAU_OWNER), None));

  for (key, asked_by) in [(KEY_WEB, BUREAU.to_owned()), (KEY_AGENCY, OWNER_SUPERVISOR.to_owned())] {
    held.lock().unwrap().made.clear();
    let client = reqwest::Client::builder().no_proxy().build().expect("an HTTP client");
    let request = client
      .post(format!("{}/notes/n1/agent", ran.address))
      .bearer_auth(key)
      .header("Owner-Key", OWNER)
      .header("Owner-Role", "administrator")
      .json(&passage());
    let (status, answer) = answered(request).await;
    assert_eq!(status, StatusCode::OK, "{key}: {answer}");
    let slot = made(&held).into_iter().find(|call| call.path == "/slot-requests").expect("a slot");
    assert_eq!(slot.body["askedBy"], json!(asked_by), "{key}");
  }
}

#[tokio::test]
async fn agency_is_asked_under_the_notes_key_first_and_once_more_under_the_token_where_it_refuses() {
  let (address, _accounts) = stand_designed().await;
  for takes_key in [true, false] {
    let (_scratch, ran, held) = ground_over("keyed-agency", true, "", Some(&address)).await;
    held.lock().unwrap().takes_key = takes_key;

    let (status, answer) =
      answered(ran.as_reader("POST", "/notes/n1/agent", OWNER, "member").json(&passage())).await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    let held = held.lock().unwrap();
    let each: &[&str] = if takes_key { &[KEY_OWN] } else { &[KEY_OWN, AGENCY_TOKEN] };
    assert_eq!(held.bearers, each.repeat(held.made.len()), "a key taken: {takes_key}");
  }
}
