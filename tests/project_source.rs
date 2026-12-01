//! The note service as a project's source (`docs/api.md`, 「As a project's source」): the three reads answer the
//! reader `Owner-Key` names, and nothing of a note that reader does not read.

use axum::http::StatusCode;
use serde_json::json;

use crate::support::{Ran, Scratch, answered, held_port, note_body, sample_doc, settings};

async fn started(name: &str) -> (Ran, Scratch) {
  let scratch = Scratch::make(name);
  let (listener, listen) = held_port().await;
  let ran = Ran::start(settings(&scratch, listen), listener).await;
  (ran, scratch)
}

fn as_reader(ran: &Ran, method: &str, path: &str, reader: &str) -> reqwest::RequestBuilder {
  ran.call(method, path).header("Owner-Key", reader)
}

#[tokio::test]
async fn a_reader_finds_resolves_and_reads_their_own_note_and_nothing_of_anothers() {
  let (ran, _scratch) = started("source").await;
  let (made, _) =
    answered(ran.call("POST", "/notes?owner=2").json(&note_body("n1", "Launch plan", &sample_doc(1))))
      .await;
  assert_eq!(made, StatusCode::CREATED);
  answered(ran.call("POST", "/notes?owner=3").json(&note_body("n9", "Private", &sample_doc(2)))).await;

  let (_, found) = answered(as_reader(&ran, "GET", "/project-source/find?kind=note&q=Launch", "2")).await;
  let (_, recent) = answered(as_reader(&ran, "GET", "/project-source/find?kind=note", "2")).await;
  let (_, resolved) = answered(
    as_reader(&ran, "POST", "/project-source/resolve", "2")
      .json(&json!({ "refs": ["2:n1", "3:n9", "2:gone"] })),
  )
  .await;
  let (read, text) = answered(as_reader(&ran, "GET", "/project-source/read?ref=2:n1", "2")).await;
  let (refused, _) = answered(as_reader(&ran, "GET", "/project-source/read?ref=3:n9", "2")).await;

  assert_eq!(found["items"], json!([{ "ref": "2:n1", "title": "Launch plan" }]));
  assert_eq!(recent["items"][0]["ref"], "2:n1");
  assert_eq!(resolved["items"][0]["state"], "ok");
  assert_eq!(resolved["items"][0]["title"], "Launch plan");
  assert_eq!(resolved["items"][0]["path"], "/note/n1");
  assert_eq!(resolved["items"][1], json!({ "ref": "3:n9", "state": "refused" }));
  assert_eq!(resolved["items"][2], json!({ "ref": "2:gone", "state": "gone" }));
  assert_eq!(read, StatusCode::OK);
  assert!(text["text"].as_str().unwrap().starts_with("# Launch plan"));
  assert_eq!(refused, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_console_credential_reaches_no_source_read() {
  let (ran, _scratch) = started("source-console").await;

  let (status, _) = answered(ran.as_reader("GET", "/project-source/find?kind=note", "2", "member")).await;

  assert_eq!(status, StatusCode::FORBIDDEN);
}
