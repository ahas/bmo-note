//! A call under a unit's own key (`docs/api.md`, 「Who calls」): the account service's word on the key, the person
//! it acts for and what the note's own design (`relations.toml`) gives it, over a stand-in that answers
//! `POST /callers/check` from that design. The tokens are kept beside the keys, so the old way stands as it did.
//! A share link opens only by the relation written for it.

use axum::http::StatusCode;
use reqwest::Method;
use serde_json::{Value, json};

use crate::standin::{
  KEY_ACTING, KEY_AGENCY, KEY_PROJECT, KEY_STRANGER, KEY_TESTBED, KEY_UNKNOWN, KEY_WEB, Stood, Tuple,
  keyed_settings, stand_designed,
};
use crate::support::{CONSOLE, Ran, Scratch, TOKEN, answered, held_port, sample_doc};

const OWNER: &str = "7";
const ADMINISTRATOR: &str = "1";
const OTHER: &str = "8";
const SOURCE: &str = "/project-source/find";

/// The service over an account service holding the note's own declaration, the owner's note `n1` standing.
struct Served {
  scratch: Scratch,
  ran: Ran,
  accounts: Stood,
}

async fn served(name: &str) -> Served {
  let scratch = Scratch::make(name);
  let (address, accounts) = stand_designed().await;
  accounts.lock().unwrap().administrators.insert(format!("user:{ADMINISTRATOR}"));
  let (listener, listen) = held_port().await;
  let ran = Ran::start(keyed_settings(&scratch, listen, &address), listener).await;
  let served = Served {
    scratch,
    ran,
    accounts,
  };
  let note = json!({ "id": "n1", "doc": bmo_note::doc::titled(&sample_doc(1), "Plans") });
  let (status, made) = served.ask(Method::POST, "/notes", KEY_WEB, Some(OWNER), Some(note)).await;
  assert_eq!(status, StatusCode::CREATED, "{made}");

  served
}

impl Served {
  /// A call with `bearer`, for `owner` where one is given, as a member.
  async fn ask(
    &self,
    method: Method,
    path: &str,
    bearer: &str,
    owner: Option<&str>,
    body: Option<Value>,
  ) -> (StatusCode, Value) {
    let client = reqwest::Client::builder().no_proxy().build().expect("an HTTP client");
    let mut request = client
      .request(method, format!("{}{path}", self.ran.address))
      .bearer_auth(bearer)
      .header("accept", "application/json");
    if let Some(owner) = owner {
      request = request.header("owner-key", owner).header("owner-role", "member");
    }
    if let Some(body) = body {
      request = request.json(&body);
    }

    answered(request).await
  }

  async fn status(&self, method: Method, path: &str, bearer: &str, owner: Option<&str>) -> u16 {
    self.ask(method, path, bearer, owner, None).await.0.as_u16()
  }

  /// The relations the stand-in holds on links.
  fn link_relations(&self) -> Vec<Tuple> {
    let accounts = self.accounts.lock().unwrap();

    accounts
      .written
      .iter()
      .filter(|(subject, ..)| subject.starts_with("link:"))
      .cloned()
      .collect()
  }

  /// A link of `n1` ending at `ends`; its token.
  async fn linked(&self, ends: Option<i64>) -> String {
    let body = json!({ "expiresAt": ends });
    let (status, link) = self.ask(Method::POST, "/notes/n1/link", KEY_WEB, Some(OWNER), Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{link}");

    link["token"].as_str().expect("the link names its token").to_owned()
  }
}

#[tokio::test]
async fn a_unit_no_line_names_reads_the_named_readers_linked_notes_and_nothing_else() {
  let served = served("linked").await;
  let manifest = bmo_app_service::manifest!().expect("the manifest reads");
  let kind = &manifest.attach.expect("the note attaches").links[0].kind;
  let find = format!("/links/find?kind={kind}");

  let (status, found) = served.ask(Method::GET, &find, KEY_STRANGER, Some(OWNER), None).await;
  assert_eq!((status, &found["items"][0]["ref"]), (StatusCode::OK, &json!("7:n1")), "{found}");
  let resolving = json!({ "refs": ["7:n1"] });
  let (_, theirs) = served
    .ask(Method::POST, "/links/resolve", KEY_STRANGER, Some(OTHER), Some(resolving))
    .await;
  assert_eq!(theirs["items"][0], json!({ "ref": "7:n1", "state": "refused" }));
  assert_eq!(served.status(Method::GET, "/links/read?ref=7:n1", KEY_STRANGER, Some(OWNER)).await, 200);
  assert_eq!(served.status(Method::GET, "/links/read?ref=7:n1", KEY_STRANGER, Some(OTHER)).await, 403);

  assert_eq!(served.status(Method::GET, &find, KEY_UNKNOWN, Some(OWNER)).await, 403);
  assert_eq!(served.status(Method::GET, &find, KEY_STRANGER, None).await, 403);
  for path in ["/notes", "/notes/n1", SOURCE, "/events", "/shares/some-token", "/health"] {
    assert_eq!(served.status(Method::GET, path, KEY_STRANGER, Some(OWNER)).await, 403, "{path}");
  }
}

#[tokio::test]
async fn the_console_and_the_tool_hosts_keys_act_for_the_person_they_name() {
  let served = served("acting").await;

  for key in [KEY_WEB, KEY_AGENCY] {
    let (status, listed) = served.ask(Method::GET, "/notes", key, Some(OWNER), None).await;
    assert_eq!(status, StatusCode::OK, "{key}: {listed}");
    let note = json!({ "id": key, "doc": sample_doc(2) });
    let (status, made) = served.ask(Method::POST, "/notes", key, Some(OWNER), Some(note)).await;
    assert_eq!(status, StatusCode::CREATED, "{key}: {made}");
  }

  // The tokens still open the same road.
  assert_eq!(served.status(Method::GET, "/notes", TOKEN, Some(OWNER)).await, 200);
  assert_eq!(served.status(Method::GET, "/notes", CONSOLE, Some(OWNER)).await, 200);
}

#[tokio::test]
async fn a_key_holding_no_line_is_refused_even_where_its_unit_acts_for_the_person() {
  let served = served("nothing").await;

  // The person may, and the first unit acts for them: the unit's own line is what is missing.
  for key in [KEY_ACTING, KEY_UNKNOWN] {
    for path in ["/notes", "/notes/n1", SOURCE, "/events"] {
      assert_eq!(served.status(Method::GET, path, key, Some(OWNER)).await, 403, "{key} {path}");
    }
    for path in ["/shares/some-token", "/health", "/accounts/9/removal"] {
      assert_eq!(served.status(Method::GET, path, key, None).await, 403, "{key} {path}");
    }
  }
}

#[tokio::test]
async fn each_unit_reaches_its_own_class_of_routes_alone() {
  let served = served("classes").await;

  assert_eq!(served.status(Method::GET, SOURCE, KEY_PROJECT, Some(OWNER)).await, 200);
  assert_eq!(served.status(Method::GET, SOURCE, KEY_WEB, Some(OWNER)).await, 403);
  assert_eq!(served.status(Method::GET, "/notes", KEY_PROJECT, Some(OWNER)).await, 403);
  assert_eq!(served.status(Method::GET, "/health", KEY_TESTBED, None).await, 200);
  assert_eq!(served.status(Method::GET, "/health", KEY_WEB, None).await, 403);
  assert_eq!(served.status(Method::GET, "/health", TOKEN, None).await, 200);
}

#[tokio::test]
async fn a_key_naming_no_person_is_never_the_platform() {
  let served = served("nobody").await;

  // The console's key holds the screens, and still needs the person the route is for.
  assert_eq!(served.status(Method::GET, "/notes?owner=7", KEY_WEB, None).await, 403);
  assert_eq!(served.status(Method::GET, SOURCE, KEY_PROJECT, None).await, 403);
  assert_eq!(served.status(Method::GET, "/notes", KEY_WEB, Some("someone")).await, 403);
  // The whole stream is the one thing read for nobody, and by the console alone.
  assert_eq!(served.status(Method::GET, "/events", KEY_WEB, None).await, 200);
  assert_eq!(served.status(Method::GET, "/events", KEY_AGENCY, None).await, 403);
}

#[tokio::test]
async fn a_removal_is_the_consoles_for_an_administrator_alone() {
  let served = served("removal").await;
  let removal = "/accounts/9/removal";

  assert_eq!(served.status(Method::GET, removal, KEY_WEB, Some(ADMINISTRATOR)).await, 200);
  assert_eq!(served.status(Method::GET, removal, KEY_WEB, Some(OWNER)).await, 403);
  assert_eq!(served.status(Method::GET, removal, KEY_AGENCY, Some(ADMINISTRATOR)).await, 403);
}

#[tokio::test]
async fn a_key_is_refused_where_the_account_service_answers_no_check() {
  let served = served("unanswered").await;

  served.accounts.lock().unwrap().callers_fail = true;

  let (status, refused) = served.ask(Method::GET, "/notes", KEY_WEB, Some(OWNER), None).await;
  assert_eq!(
    (status.as_u16(), refused["code"].as_str()),
    (503, Some("access-unchecked")),
    "{refused}"
  );
  assert_eq!(served.status(Method::GET, "/notes", TOKEN, Some(OWNER)).await, 200);
}

#[tokio::test]
async fn the_consoles_key_reaches_the_face_and_no_other_units_does() {
  let served = served("face").await;
  let manifest = "/console-manifest";

  assert_eq!(served.status(Method::GET, manifest, KEY_WEB, None).await, 200);
  assert_eq!(served.status(Method::GET, manifest, KEY_AGENCY, None).await, 401);
  assert_eq!(served.status(Method::GET, manifest, CONSOLE, None).await, 200);
  // The service's own token is refused without being asked about.
  served.accounts.lock().unwrap().seen.clear();
  assert_eq!(served.status(Method::GET, manifest, TOKEN, None).await, 401);
  assert!(
    served
      .accounts
      .lock()
      .unwrap()
      .seen
      .iter()
      .all(|(line, _)| line != "POST /callers/check")
  );
}

#[tokio::test]
async fn a_share_link_opens_by_the_relation_written_for_it() {
  let served = served("links").await;
  let ends = 4_000_000_000_000;
  let token = served.linked(Some(ends)).await;
  let read = format!("/shares/{token}");

  let written = served.link_relations();
  assert_eq!(written.len(), 1, "{written:?}");
  let (subject, relation, object) = &written[0];
  assert_eq!(relation, "viewer");
  assert_eq!(object, &subject.replace("link:", "note/link:"));
  assert_eq!(subject.len(), "link:".len() + 64);
  assert_eq!(served.accounts.lock().unwrap().ends.get(&written[0]), Some(&ends));

  // The console's key reads it naming no person; the tool host's may not.
  assert_eq!(served.status(Method::GET, &read, KEY_WEB, None).await, 200);
  assert_eq!(served.status(Method::GET, &read, KEY_AGENCY, None).await, 403);

  // A relation taken away in the account service stays away.
  served.accounts.lock().unwrap().written.remove(&written[0]);
  assert_eq!(served.status(Method::GET, &read, TOKEN, None).await, 404);
  assert!(served.link_relations().is_empty());
}

#[tokio::test]
async fn a_link_made_before_relations_is_written_at_its_first_opening_and_taken_off_with_it() {
  let served = served("old-links").await;
  let token = served.linked(None).await;
  let read = format!("/shares/{token}");

  served.accounts.lock().unwrap().written.clear();
  rusqlite::Connection::open(served.scratch.join("note.db"))
    .expect("the store opens")
    .execute("DELETE FROM related_links", [])
    .expect("the links are reset");

  assert_eq!(served.status(Method::GET, &read, TOKEN, None).await, 200);
  assert_eq!(served.link_relations().len(), 1);

  assert_eq!(served.status(Method::DELETE, "/notes/n1/link", KEY_WEB, Some(OWNER)).await, 204);
  assert!(served.link_relations().is_empty());
}
