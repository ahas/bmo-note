//! The people search (`docs/api.md`, 「People」): the account service's directory read for the reader, each
//! person by the account key a share names, and refused saying why where no account service is named or it
//! does not answer.

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Json;
use axum::routing::get;
use serde_json::json;

use crate::support::{Ran, Scratch, answered, held_port, settings};

/// What the stand-in account service was asked: the reader's key, its token and the query.
type Asked = Arc<Mutex<Vec<(String, String, String)>>>;

/// A stand-in account service answering its people search with two people, one with no unit or title.
async fn stand_in_directory() -> (String, Asked, tokio::task::JoinHandle<()>) {
  let asked: Asked = Arc::default();
  let app = Router::new()
    .route(
      "/users/search",
      get(|State(asked): State<Asked>, headers: HeaderMap, Query(query): Query<Vec<(String, String)>>| async move {
        let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok()).unwrap_or("").to_owned();
        let query = query.iter().map(|(key, value)| format!("{key}={value}")).collect::<Vec<_>>().join("&");
        asked.lock().expect("the record").push((header("owner-key"), header("authorization"), query));
        Json(json!({ "people": [
          { "user": "7", "name": "Kim Minji", "organization": "Design", "jobTitle": "Lead", "duty": "Kept out of the answer" },
          { "user": "8", "name": "Lee Jun" },
          { "name": "Nobody's key" },
        ] }))
      }),
    )
    .with_state(asked.clone());
  let (listener, address) = held_port().await;
  let task = tokio::spawn(async move {
    let _ = axum::serve(listener, app).await;
  });
  (format!("http://{address}"), asked, task)
}

#[tokio::test]
async fn the_reader_s_directory_answers_each_person_by_the_key_a_share_names() {
  let (directory, asked, task) = stand_in_directory().await;
  let scratch = Scratch::make("people");
  let (listener, listen) = held_port().await;
  let mut own = settings(&scratch, listen);
  own.accounts.address = directory;
  own.accounts.token = "accounts-token".to_owned();
  let ran = Ran::start(own, listener).await;

  let (status, found) = answered(ran.call("GET", "/people?q=kim&limit=5").header("Owner-Key", "1")).await;
  assert_eq!(status, StatusCode::OK, "{found}");
  assert_eq!(
    found,
    json!({ "items": [
      { "user": "7", "name": "Kim Minji", "unit": "Design", "title": "Lead" },
      { "user": "8", "name": "Lee Jun", "unit": "", "title": "" },
    ], "more": false })
  );
  assert_eq!(
    asked.lock().expect("the record").as_slice(),
    [("1".to_owned(), "Bearer accounts-token".to_owned(), "q=kim&limit=5".to_owned())]
  );

  for query in ["", "?q=", "?q=kim&limit=0", "?q=kim&limit=51"] {
    let (status, _) = answered(ran.call("GET", &format!("/people{query}")).header("Owner-Key", "1")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{query}");
  }
  task.abort();

  let (status, answer) = answered(ran.call("GET", "/people?q=kim").header("Owner-Key", "1")).await;
  assert_eq!(
    (status, answer["code"].as_str()),
    (StatusCode::BAD_GATEWAY, Some("directory-failed")),
    "{answer}"
  );
}

#[tokio::test]
async fn no_account_service_named_answers_no_directory() {
  let scratch = Scratch::make("people-none");
  let (listener, listen) = held_port().await;
  let ran = Ran::start(settings(&scratch, listen), listener).await;
  let (status, answer) = answered(ran.call("GET", "/people?q=kim").header("Owner-Key", "1")).await;
  assert_eq!(
    (status, answer["code"].as_str()),
    (StatusCode::SERVICE_UNAVAILABLE, Some("no-directory"))
  );
}
