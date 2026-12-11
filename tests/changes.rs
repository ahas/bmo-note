//! A change of part of a note (`docs/api.md`, 「Changing part of a note」): blocks named by their ids replaced,
//! put in and taken out on the stored document, from the version the writer read and from no other, by the
//! owner and a member holding `edit`, and published with the version it made.

use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::support::{Ran, Scratch, answered, held_port, settings};

const OWNER: &str = "1";
const MEMBER: &str = "2";

fn paragraph(block: &str, words: &str) -> Value {
  json!({ "type": "paragraph", "attrs": { "block": block }, "content": [{ "type": "text", "text": words }] })
}

/// A note `n` of the owner's: a title and three paragraphs `a`, `b` and `c`, `b` holding a bold word.
async fn ground(name: &str) -> (Scratch, Ran) {
  let scratch = Scratch::make(name);
  let (listener, listen) = held_port().await;
  let ran = Ran::start_naming_everyone(settings(&scratch, listen), listener).await;
  let doc = json!({ "type": "doc", "content": [
    { "type": "title", "content": [{ "type": "text", "text": "Plans" }] },
    paragraph("a", "First"),
    { "type": "paragraph", "attrs": { "block": "b" }, "content": [
      { "type": "text", "text": "Second " },
      { "type": "text", "text": "bold", "marks": [{ "type": "bold" }] },
    ] },
    paragraph("c", "Third"),
  ] });
  let (status, made) =
    answered(ran.as_reader("POST", "/notes", OWNER, "member").json(&json!({ "id": "n", "doc": doc })))
      .await;
  assert_eq!(status, StatusCode::CREATED, "{made}");
  (scratch, ran)
}

async fn stored(ran: &Ran, key: &str, path: &str) -> Value {
  let (status, note) = answered(ran.as_reader("GET", path, key, "member")).await;
  assert_eq!(status, StatusCode::OK, "{note}");
  note
}

fn blocks(note: &Value) -> Vec<(String, String)> {
  note["doc"]["content"]
    .as_array()
    .expect("a document holds nodes")
    .iter()
    .map(|node| {
      let words: String = node["content"]
        .as_array()
        .map(|inline| inline.iter().filter_map(|text| text["text"].as_str()).collect())
        .unwrap_or_default();
      (
        node["attrs"]["block"]
          .as_str()
          .unwrap_or(node["type"].as_str().unwrap_or(""))
          .to_owned(),
        words,
      )
    })
    .collect()
}

#[tokio::test]
async fn blocks_are_replaced_put_in_and_taken_out_by_their_ids_with_the_rest_untouched() {
  let (_scratch, ran) = ground("changes").await;

  let (status, answer) = answered(ran.as_reader("POST", "/notes/n/changes", OWNER, "member").json(&json!({
    "version": 1,
    "title": "Plans for May",
    "changes": [
      { "op": "replace", "block": "a", "node": paragraph("someone-elses", "First, rewritten") },
      { "op": "insert", "after": "a", "nodes": [paragraph("a", "Between"), { "type": "horizontalRule" }] },
      { "op": "insert", "nodes": [paragraph("", "Last")] },
      { "op": "remove", "block": "c" },
    ],
  })))
  .await;
  assert_eq!(status, StatusCode::OK, "{answer}");
  assert_eq!(answer["note"]["version"], 2);
  assert_eq!(answer["note"]["title"], "Plans for May");
  let written = answer["blocks"].as_array().expect("the ids each change wrote");
  assert_eq!(written[0], json!(["a"]));
  let between = written[1][0].as_str().expect("a fresh id").to_owned();
  let rule = written[1][1].as_str().expect("a fresh id").to_owned();
  let last = written[2][0].as_str().expect("a fresh id").to_owned();
  assert_eq!(written[3], json!([]));
  assert!(
    ![&between, &rule, &last]
      .iter()
      .any(|id| ["a", "b", "c", "someone-elses", ""].contains(&id.as_str()))
  );

  let note = stored(&ran, OWNER, "/notes/n").await;
  assert_eq!(
    blocks(&note),
    [
      ("title".to_owned(), "Plans for May".to_owned()),
      ("a".to_owned(), "First, rewritten".to_owned()),
      (between, "Between".to_owned()),
      (rule, String::new()),
      ("b".to_owned(), "Second bold".to_owned()),
      (last, "Last".to_owned()),
    ]
  );
  // The block no change named stands as it stood, its marks with it.
  assert_eq!(note["doc"]["content"][4]["content"][1]["marks"], json!([{ "type": "bold" }]));
}

#[tokio::test]
async fn a_change_made_from_any_version_but_the_stored_one_is_refused_and_writes_nothing() {
  let (_scratch, ran) = ground("changes-conflict").await;
  // The person writes in the meantime: the note moves to version 2.
  let mut doc = stored(&ran, OWNER, "/notes/n").await["doc"].clone();
  doc["content"][1] = paragraph("a", "Written by the person");
  let (status, _) = answered(
    ran
      .as_reader("PATCH", "/notes/n", OWNER, "member")
      .json(&json!({ "version": 1, "doc": doc })),
  )
  .await;
  assert_eq!(status, StatusCode::OK);

  for version in [1, 3] {
    let (status, answer) =
      answered(ran.as_reader("POST", "/notes/n/changes", OWNER, "member").json(&json!({
        "version": version,
        "changes": [{ "op": "replace", "block": "a", "node": paragraph("a", "Written by the tool") }],
      })))
      .await;
    assert_eq!(
      (status, answer["code"].as_str()),
      (StatusCode::CONFLICT, Some("version-conflict")),
      "{answer}"
    );
    assert_eq!(answer["note"]["version"], 2);
  }
  let note = stored(&ran, OWNER, "/notes/n").await;
  assert_eq!(note["version"], 2);
  assert_eq!(blocks(&note)[1].1, "Written by the person");
}

#[tokio::test]
async fn a_change_naming_what_the_note_does_not_hold_or_no_block_is_refused_whole() {
  let (_scratch, ran) = ground("changes-refused").await;
  let refused = [
    (json!({ "op": "remove", "block": "gone" }), StatusCode::UNPROCESSABLE_ENTITY, "no-block"),
    (
      json!({ "op": "insert", "before": "gone", "nodes": [] }),
      StatusCode::UNPROCESSABLE_ENTITY,
      "no-block",
    ),
    (
      json!({ "op": "insert", "nodes": [{ "type": "text", "text": "loose" }] }),
      StatusCode::UNPROCESSABLE_ENTITY,
      "bad-doc",
    ),
    (
      json!({ "op": "replace", "block": "a", "node": { "type": "title" } }),
      StatusCode::UNPROCESSABLE_ENTITY,
      "bad-doc",
    ),
    // A kind the note does not hold, an item outside its list, and a list holding what is no item of it: none
    // could stand in the editor.
    (
      json!({ "op": "replace", "block": "a", "node": { "type": "widget" } }),
      StatusCode::UNPROCESSABLE_ENTITY,
      "bad-doc",
    ),
    (
      json!({ "op": "insert", "after": "a", "nodes": [{ "type": "listItem", "content": [paragraph("", "x")] }] }),
      StatusCode::UNPROCESSABLE_ENTITY,
      "bad-doc",
    ),
    (
      json!({ "op": "replace", "block": "a", "node": { "type": "bulletList", "content": [paragraph("", "x")] } }),
      StatusCode::UNPROCESSABLE_ENTITY,
      "bad-doc",
    ),
    (
      json!({ "op": "replace", "block": "a", "node": { "type": "paragraph", "content": [
        { "type": "text", "text": "x", "marks": [{ "type": "sparkle" }] },
      ] } }),
      StatusCode::UNPROCESSABLE_ENTITY,
      "bad-doc",
    ),
    (
      json!({ "op": "insert", "before": "a", "after": "b", "nodes": [paragraph("", "x")] }),
      StatusCode::UNPROCESSABLE_ENTITY,
      "bad-doc",
    ),
    (json!({ "op": "rename", "block": "a" }), StatusCode::BAD_REQUEST, "bad-request"),
  ];
  for (change, status, code) in refused {
    let (given, answer) = answered(
      ran
        .as_reader("POST", "/notes/n/changes", OWNER, "member")
        .json(&json!({ "version": 1, "changes": [{ "op": "remove", "block": "c" }, change] })),
    )
    .await;
    assert_eq!((given, answer["code"].as_str()), (status, Some(code)), "{answer}");
  }
  let (status, answer) = answered(
    ran
      .as_reader("POST", "/notes/n/changes", OWNER, "member")
      .json(&json!({ "version": 1 })),
  )
  .await;
  assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
  // Nothing landed: the first change of each call was taken back with the refusal.
  let note = stored(&ran, OWNER, "/notes/n").await;
  assert_eq!((note["version"].as_i64(), blocks(&note).len()), (Some(1), 4));

  // A list of its own items and a table stand where any block does.
  let list =
    json!({ "type": "bulletList", "content": [{ "type": "listItem", "content": [paragraph("", "One")] }] });
  let table = json!({ "type": "table", "content": [{ "type": "tableRow", "content": [
    { "type": "tableCell", "content": [paragraph("", "Cell")] },
  ] }] });
  let (status, answer) =
    answered(ran.as_reader("POST", "/notes/n/changes", OWNER, "member").json(&json!({
      "version": 1,
      "changes": [{ "op": "insert", "after": "a", "nodes": [list, table] }],
    })))
    .await;
  assert_eq!(status, StatusCode::OK, "{answer}");
}

#[tokio::test]
async fn a_member_changes_as_far_as_the_share_opens_and_the_change_is_published_with_its_version() {
  let (_scratch, ran) = ground("changes-member").await;
  let change =
    json!({ "version": 1, "changes": [{ "op": "insert", "nodes": [paragraph("", "From the member")] }] });
  let (status, _) =
    answered(ran.as_reader("POST", "/notes/n/changes?owner=1", MEMBER, "member").json(&change)).await;
  assert_eq!(status, StatusCode::NOT_FOUND, "a note not shared stands as none");

  answered(
    ran
      .as_reader("POST", "/notes/n/members", OWNER, "member")
      .json(&json!({ "users": [MEMBER], "permission": "read" })),
  )
  .await;
  let (status, answer) =
    answered(ran.as_reader("POST", "/notes/n/changes?owner=1", MEMBER, "member").json(&change)).await;
  assert_eq!((status, answer["code"].as_str()), (StatusCode::FORBIDDEN, Some("forbidden")));

  answered(
    ran
      .as_reader("PATCH", "/notes/n/members/2", OWNER, "member")
      .json(&json!({ "permission": "edit" })),
  )
  .await;
  let (status, answer) =
    answered(ran.as_reader("POST", "/notes/n/changes?owner=1", MEMBER, "member").json(&change)).await;
  assert_eq!(status, StatusCode::OK, "{answer}");
  assert_eq!(
    (answer["note"]["access"].as_str(), answer["note"]["version"].as_i64()),
    (Some("edit"), Some(2))
  );

  let (_, events) = answered(
    ran
      .as_reader("GET", "/events?kinds=note.saved", OWNER, "member")
      .header("accept", "application/json"),
  )
  .await;
  let saved: Vec<&Value> =
    events["items"].as_array().expect("a page").iter().map(|event| &event["data"]).collect();
  assert_eq!(saved.last(), Some(&&json!({ "noteId": "n", "owner": OWNER, "version": 2 })));

  answered(ran.as_reader("DELETE", "/notes/n", OWNER, "member")).await;
  let (status, answer) = answered(
    ran
      .as_reader("POST", "/notes/n/changes", OWNER, "member")
      .json(&json!({ "version": 2, "title": "Late" })),
  )
  .await;
  assert_eq!((status, answer["code"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("trashed")));
}
