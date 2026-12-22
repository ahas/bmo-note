//! The account service as the tests of keys stand it in: the relations written, the units' keys and what each
//! declared, answering `POST /callers/check` as the account service does: with `for` it asks whether the unit acts
//! for the person and the person holds the relation, and never reads the unit's own line.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use bmo_note::settings::Settings;
use serde_json::{Value, json};

use crate::support::{Scratch, held_port, settings};

pub const ACCOUNTS_TOKEN: &str = "accounts-token";

pub const KEY_OWN: &str = "key-note";
pub const KEY_WEB: &str = "key-web";
pub const KEY_AGENCY: &str = "key-agency";
pub const KEY_PROJECT: &str = "key-project";
pub const KEY_TESTBED: &str = "key-testbed";
/// A unit that acts for every person and holds no line of the note's.
pub const KEY_ACTING: &str = "key-acting";
/// A unit no line of the note's names and that acts for nobody.
pub const KEY_STRANGER: &str = "key-stranger";
/// A key the account service does not know.
pub const KEY_UNKNOWN: &str = "key-unknown";

/// A subject, a relation and an object.
pub type Tuple = (String, String, String);

pub fn tuple(subject: &str, relation: &str, object: &str) -> Tuple {
  (subject.to_owned(), relation.to_owned(), object.to_owned())
}

#[derive(Default)]
pub struct Accounts {
  pub written: BTreeSet<Tuple>,
  /// The end each written relation was given, in epoch milliseconds.
  pub ends: BTreeMap<Tuple, i64>,
  /// The keys known, each the namespace of the unit it belongs to.
  pub keys: BTreeMap<String, String>,
  /// What units declared: each the namespace of the key it was made under, and its lines.
  pub declared: Vec<(String, Vec<Value>)>,
  /// The statuses the next declarations are answered with, in order, before one is taken.
  pub declare_answers: VecDeque<u16>,
  pub declare_calls: usize,
  /// The people who are the platform's administrators, each `user:<id>`: they hold every relation.
  pub administrators: BTreeSet<String>,
  /// Every request's method and path, and the `Caller-Key` it carried.
  pub seen: Vec<(String, Option<String>)>,
  /// Whether a request carrying `Caller-Key` is refused, as a service that does not take the key does.
  pub refuses_keys: bool,
  /// Whether every caller check fails.
  pub callers_fail: bool,
}

impl Accounts {
  /// Lays the note's own declaration down as the account service holds it, as a start would have declared it.
  fn take_design(&mut self) {
    let lines = bmo_note::declared::lines()
      .expect("relations.toml reads")
      .into_iter()
      .map(|line| json!({ "subject": line.subject, "relation": line.relation, "object": line.object }))
      .collect();

    self.declared.push(("note".to_owned(), lines));
  }

  /// Whether a declared line or a written relation gives `subject` `relation` on `object`, or on its whole kind.
  fn gives(&self, subject: &str, relation: &str, object: &str) -> bool {
    let kind = object.split_once(':').map(|(kind, _)| format!("{kind}:*")).unwrap_or_default();
    let declared = self.declared.iter().flat_map(|(_, lines)| lines).map(|line| {
      let text = |name: &str| line[name].as_str().unwrap_or_default();

      tuple(text("subject"), text("relation"), text("object"))
    });

    self.written.iter().cloned().chain(declared).any(|(who, held, on)| {
      let implied = held == relation
        || (relation != "act_for" && (held == "owner" || (held == "editor" && relation == "viewer")));

      (who == subject || (who == "service:*" && subject.starts_with("service:")))
        && implied
        && (on == object || on == kind)
    })
  }

  fn caller(
    &self,
    key: &str,
    relation: &str,
    object: &str,
    person: Option<&str>,
  ) -> (Option<String>, bool) {
    let Some(namespace) = self.keys.get(key) else { return (None, false) };
    let unit = format!("service:{namespace}");
    let own = object.split_once('/').map_or("", |(own, _)| own);
    let held = match person {
      None => self.gives(&unit, relation, object),
      Some(person) => {
        let id = person.trim_start_matches("user:");

        self.gives(&unit, "act_for", &format!("{own}/user:{id}"))
          && (self.administrators.contains(person)
            || self.gives(person, relation, object)
            || self.gives("user:*", relation, object))
      }
    };

    (Some(namespace.clone()), held)
  }
}

pub type Stood = Arc<Mutex<Accounts>>;

fn text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
  headers.get(name).and_then(|value| value.to_str().ok())
}

fn refused(status: StatusCode) -> Response {
  (status, Json(json!({ "code": "refused", "error": "refused" }))).into_response()
}

/// Records the request and answers the refusal it meets before its route, if any: no server token, or a key at a
/// stand-in that refuses keys.
fn barred(accounts: &mut Accounts, line: &str, headers: &HeaderMap) -> Option<Response> {
  let key = text(headers, "caller-key").map(str::to_owned);

  accounts.seen.push((line.to_owned(), key.clone()));

  if text(headers, header::AUTHORIZATION.as_str()) != Some(&format!("Bearer {ACCOUNTS_TOKEN}")) {
    return Some(refused(StatusCode::UNAUTHORIZED));
  }

  (key.is_some() && accounts.refuses_keys).then(|| refused(StatusCode::FORBIDDEN))
}

fn asked(body: &Value) -> Tuple {
  let text = |name: &str| body[name].as_str().unwrap_or_default();

  tuple(text("subject"), text("relation"), text("object"))
}

async fn check(State(stood): State<Stood>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
  let mut accounts = stood.lock().expect("the stand-in opens");

  if let Some(refusal) = barred(&mut accounts, "POST /relations/check", &headers) {
    return refusal;
  }

  let (subject, relation, object) = asked(&body);

  Json(json!({ "allowed": accounts.gives(&subject, &relation, &object) })).into_response()
}

async fn write(State(stood): State<Stood>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
  let mut accounts = stood.lock().expect("the stand-in opens");

  if let Some(refusal) = barred(&mut accounts, "PUT /relations", &headers) {
    return refusal;
  }

  if let Some(end) = body["expiresAt"].as_i64() {
    accounts.ends.insert(asked(&body), end);
  }
  accounts.written.insert(asked(&body));

  StatusCode::NO_CONTENT.into_response()
}

async fn remove(State(stood): State<Stood>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
  let mut accounts = stood.lock().expect("the stand-in opens");

  if let Some(refusal) = barred(&mut accounts, "DELETE /relations", &headers) {
    return refusal;
  }

  accounts.ends.remove(&asked(&body));
  accounts.written.remove(&asked(&body));

  StatusCode::NO_CONTENT.into_response()
}

async fn callers_check(
  State(stood): State<Stood>,
  headers: HeaderMap,
  Json(body): Json<Value>,
) -> Response {
  let mut accounts = stood.lock().expect("the stand-in opens");

  if let Some(refusal) = barred(&mut accounts, "POST /callers/check", &headers) {
    return refusal;
  }
  if accounts.callers_fail {
    return refused(StatusCode::INTERNAL_SERVER_ERROR);
  }

  let field = |name: &str| body[name].as_str().unwrap_or_default();
  let (caller, held) =
    accounts.caller(field("key"), field("relation"), field("object"), body["for"].as_str());

  Json(json!({ "caller": caller, "holds": held })).into_response()
}

async fn declared(State(stood): State<Stood>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
  let mut accounts = stood.lock().expect("the stand-in opens");

  accounts.declare_calls += 1;

  if let Some(status) = accounts.declare_answers.pop_front() {
    return refused(StatusCode::from_u16(status).expect("a status"));
  }

  let Some(namespace) = text(&headers, "caller-key").and_then(|key| accounts.keys.get(key)).cloned() else {
    return refused(StatusCode::UNAUTHORIZED);
  };
  let lines = body["relations"].as_array().cloned().unwrap_or_default();

  accounts.declared.retain(|(held, _)| *held != namespace);
  accounts.declared.push((namespace, lines));

  StatusCode::OK.into_response()
}

async fn people(State(stood): State<Stood>, headers: HeaderMap) -> Response {
  let mut accounts = stood.lock().expect("the stand-in opens");

  if let Some(refusal) = barred(&mut accounts, "GET /users/search", &headers) {
    return refusal;
  }

  Json(json!({ "people": [] })).into_response()
}

/// The stand-in, knowing the tests' keys and no design: its address and what it holds.
pub async fn stand_accounts() -> (String, Stood) {
  let stood = Stood::default();

  stood.lock().expect("the stand-in opens").keys = [
    (KEY_OWN, "note"),
    (KEY_WEB, "web"),
    (KEY_AGENCY, "agency"),
    (KEY_PROJECT, "project"),
    (KEY_TESTBED, "testbed"),
    (KEY_ACTING, "acting"),
    (KEY_STRANGER, "shelf"),
  ]
  .into_iter()
  .map(|(key, unit)| (key.to_owned(), unit.to_owned()))
  .collect();

  let app = Router::new()
    .route("/relations/check", post(check))
    .route("/relations", put(write).delete(remove))
    .route("/relations/designed", put(declared))
    .route("/callers/check", post(callers_check))
    .route("/users/search", get(people))
    .with_state(stood.clone());
  let (listener, address) = held_port().await;

  tokio::spawn(async move { axum::serve(listener, app).await });

  (format!("http://{address}"), stood)
}

/// The stand-in holding the note's own declaration, and a unit that acts for everyone and holds nothing else.
pub async fn stand_designed() -> (String, Stood) {
  let (address, stood) = stand_accounts().await;

  {
    let mut accounts = stood.lock().expect("the stand-in opens");
    accounts.take_design();
    accounts.written.insert(tuple("service:acting", "act_for", "note/user:*"));
  }

  (address, stood)
}

/// The key of the unit of `namespace` kept in the data root, as the deployment's identity step leaves it.
pub fn keep_key(data_root: &Path, namespace: &str, key: &str) {
  let identity = data_root.join("env/identity");

  std::fs::create_dir_all(&identity).expect("the identity folder is made");
  std::fs::write(identity.join(format!("{namespace}.token")), format!("{key}\n"))
    .expect("the key is written");
}

/// The settings of a test service over the account service at `accounts`, its own key kept.
pub fn keyed_settings(scratch: &Scratch, listen: std::net::SocketAddr, accounts: &str) -> Settings {
  let mut settings = settings(scratch, listen);

  settings.accounts.address = accounts.to_owned();
  settings.accounts.token = ACCOUNTS_TOKEN.to_owned();
  keep_key(&settings.data_root(), "note", KEY_OWN);

  settings
}
