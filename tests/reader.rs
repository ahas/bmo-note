//! A service-token call naming a reader in `Owner-Key` (`docs/api.md`, 「The control port」): it acts for that reader
//! as a console call does, reaching another account's note only as far as the share opens it, while a service-token
//! call naming no reader acts for the account its `owner` names.

use axum::http::StatusCode;
use serde_json::json;

use crate::support::{Ran, Scratch, answered, held_port, note_body, sample_doc, settings};

const OWNER: &str = "1";
const MEMBER: &str = "2";
const STRANGER: &str = "3";

/// A call with the service token for `reader`.
fn as_service_reader(ran: &Ran, method: &str, path: &str, reader: &str) -> reqwest::RequestBuilder {
  ran.call(method, path).header("Owner-Key", reader)
}

#[tokio::test]
async fn a_reader_named_under_the_service_token_reaches_a_shared_note_with_the_share_s_rights_alone() {
  let scratch = Scratch::make("reader");
  let (listener, listen) = held_port().await;
  let ran = Ran::start(settings(&scratch, listen), listener).await;
  let (status, _) = answered(as_service_reader(&ran, "POST", "/notes", OWNER).json(&note_body(
    "n",
    "Plans",
    &sample_doc(1),
  )))
  .await;
  assert_eq!(status, StatusCode::CREATED);
  answered(
    as_service_reader(&ran, "POST", "/notes/n/members", OWNER)
      .json(&json!({ "users": [MEMBER], "permission": "read" })),
  )
  .await;

  // The member reads the note as the share opens it, and is refused what it does not.
  let (status, note) = answered(as_service_reader(&ran, "GET", "/notes/n?owner=1", MEMBER)).await;
  assert_eq!((status, note["access"].as_str()), (StatusCode::OK, Some("read")), "{note}");
  let (status, answer) = answered(
    as_service_reader(&ran, "PATCH", "/notes/n?owner=1", MEMBER)
      .json(&json!({ "version": 1, "doc": sample_doc(2) })),
  )
  .await;
  assert_eq!((status, answer["code"].as_str()), (StatusCode::FORBIDDEN, Some("forbidden")));
  for refused in ["DELETE /notes/n?owner=1", "GET /notes/n/members?owner=1"] {
    let (method, path) = refused.split_once(' ').expect("a method and a path");
    let (status, _) = answered(as_service_reader(&ran, method, path, MEMBER)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
  }
  // The member's own list holds no note of the owner's, and the shared view holds it.
  let (_, own) = answered(as_service_reader(&ran, "GET", "/notes", MEMBER)).await;
  assert_eq!(own["items"], json!([]));
  let (_, shared) = answered(as_service_reader(&ran, "GET", "/notes?shared=true", MEMBER)).await;
  assert_eq!(shared["items"][0]["owner"], OWNER);

  // A reader the note is not shared with finds none, whatever `owner` names.
  let (status, _) = answered(as_service_reader(&ran, "GET", "/notes/n?owner=1", STRANGER)).await;
  assert_eq!(status, StatusCode::NOT_FOUND);

  // A reader named by an empty key is refused, never taken for the owner `owner` names.
  let (status, _) = answered(as_service_reader(&ran, "DELETE", "/notes/n?owner=1", " ")).await;
  assert_eq!(status, StatusCode::FORBIDDEN);

  // With no reader named, the service token acts for the account `owner` names, as it always has.
  let (status, note) = answered(ran.call("GET", "/notes/n?owner=1")).await;
  assert_eq!((status, note["access"].as_str()), (StatusCode::OK, Some("owner")));
}
