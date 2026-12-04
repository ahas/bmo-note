//! The hosted tool's reading entries (`docs/api.md`, 「The hosted tool」), called as the tool host calls it,
//! over the note service's own routes on a scratch store.
//!
//! Whose account a call acts for is the rule under every entry: the session record's holder, asked of a
//! stand-in receiver for its own account and for whether the turn it answers is that person's own. Two people
//! are held apart, a note one shares with the other is read with the share's rights, and a holder standing for
//! no account, a turn of mixed words and a turn the receiver says nothing of are refused before the service is
//! called. The manifest, the schemas, the manual and the entries the executable answers are held to one another
//! too.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use bmo_note::tool::{answer, entries, entry_faults, full_name, held};
use serde_json::{Value, json};

use crate::support::{Ran, Scratch, TOKEN, answered, held_port, note_body, settings};

const RECEIVER_TOKEN: &str = "receiver-test-token";
const FIRST: &str = "41";
const SECOND: &str = "42";
/// The supervisors the stand-in receiver knows, and what it tells of each.
const FIRST_HOLDER: &str = "first-bmo";
const SECOND_HOLDER: &str = "second-bmo";
const MIXED_HOLDER: &str = "group-bmo";
const SILENT_HOLDER: &str = "quiet-bmo";
const NO_ACCOUNT_HOLDER: &str = "unit-bmo";

const READING: [&str; 4] = ["note_list", "note_search", "note_read", "note_folders"];

/// What the stand-ins were asked: the supervisors the receiver was asked of, and the calls the service took.
#[derive(Default)]
struct Asked {
  supervisors: Vec<String>,
  service: usize,
}

type Shared = Arc<Mutex<Asked>>;

/// The receiver's `GET /acting-account`, answering each known supervisor as its name says.
async fn acting_account(
  State(asked): State<Shared>,
  headers: HeaderMap,
  Query(query): Query<std::collections::HashMap<String, String>>,
) -> Response {
  let bearer = headers.get("authorization").and_then(|value| value.to_str().ok()).unwrap_or_default();
  if bearer != format!("Bearer {RECEIVER_TOKEN}") {
    return (StatusCode::UNAUTHORIZED, axum::Json(json!({ "code": "unauthorized", "error": "no" })))
      .into_response();
  }
  let supervisor = query.get("supervisor").cloned().unwrap_or_default();
  asked.lock().expect("the record opens").supervisors.push(supervisor.clone());
  let told = match supervisor.as_str() {
    FIRST_HOLDER => {
      json!({ "account": FIRST.parse::<i64>().expect("a number"), "personalTurn": true, "administrator": false })
    }
    SECOND_HOLDER => json!({ "account": SECOND, "personalTurn": true, "administrator": false }),
    MIXED_HOLDER => json!({ "account": FIRST, "personalTurn": false, "administrator": false }),
    SILENT_HOLDER => json!({ "account": FIRST, "administrator": false }),
    _ => {
      return (
        StatusCode::NOT_FOUND,
        axum::Json(
          json!({ "code": "not-found", "error": "That supervisor acts for no account of its own." }),
        ),
      )
        .into_response();
    }
  };
  axum::Json(told).into_response()
}

/// A service that counts what it is called with and answers nothing: what a refused call must never reach.
async fn counted(State(asked): State<Shared>) -> Response {
  asked.lock().expect("the record opens").service += 1;
  StatusCode::IM_A_TEAPOT.into_response()
}

/// A router on a port of its own, served until the test's runtime ends.
async fn on_port(router: Router) -> String {
  let (listener, address) = held_port().await;
  tokio::spawn(async move { axum::serve(listener, router).await });
  format!("http://{address}")
}

async fn receiver(asked: &Shared) -> String {
  on_port(
    Router::new()
      .route("/acting-account", get(acting_account))
      .with_state(Arc::clone(asked)),
  )
  .await
}

/// A data root whose `env/note.toml` names the service at `listen` and the receiver at `receiver`, as the
/// deployment's own file stands them.
fn data_root(scratch: &Scratch, listen: &str, receiver: &str) -> PathBuf {
  let root = scratch.join("data");
  std::fs::create_dir_all(root.join("env")).expect("the env folder is made");
  std::fs::write(
    root.join("env/note.toml"),
    format!(
      "[server]\nlisten = \"{}\"\ntoken = \"{TOKEN}\"\n[receiver]\naddress = \"{receiver}\"\ntoken = \"{RECEIVER_TOKEN}\"\n",
      listen.trim_start_matches("http://")
    ),
  )
  .expect("the settings are written");
  root
}

/// A call as the tool host hands it: the entry, the session's holder, and the data root the record names.
fn call(root: &Path, entry: &str, holder: &str, arguments: Value) -> String {
  json!({
    "protocol": 1,
    "kind": "call",
    "entry": full_name(entry),
    "arguments": arguments,
    "session": {
      "holderName": holder, "namespaces": ["bmo"], "capabilities": ["room.tools"], "grants": [],
      "variables": { "BMO_DATA_DIR": root.to_string_lossy() }, "createdAt": 1,
    },
  })
  .to_string()
}

/// One entry's answer object, the call held to answering.
async fn asked(root: &Path, entry: &str, holder: &str, arguments: Value) -> Value {
  let result = answer(&call(root, entry, holder, arguments)).await;
  assert_eq!(result["isError"], json!(false), "{entry} as {holder}: {result}");
  assert!(result["content"][0]["text"].as_str().is_some_and(|text| !text.is_empty()), "{result}");
  result["structuredContent"].clone()
}

fn refusal_text(result: &Value) -> String {
  assert_eq!(result["isError"], json!(true), "a refusal: {result}");
  result["content"][0]["text"].as_str().expect("the refusal says why").to_owned()
}

/// A document of a title and paragraphs, each paragraph carrying the block id given beside it.
fn doc_with_blocks(title: &str, blocks: &[(&str, &str)]) -> Value {
  let paragraphs = blocks.iter().map(|(id, line)| {
    json!({ "type": "paragraph", "attrs": { "block": id }, "content": [{ "type": "text", "text": line }] })
  });
  json!({
    "type": "doc",
    "content": std::iter::once(json!({ "type": "title", "content": [{ "type": "text", "text": title }] }))
      .chain(paragraphs)
      .collect::<Vec<_>>(),
  })
}

async fn made(ran: &Ran, owner: &str, id: &str, title: &str, doc: &Value) {
  let (status, answer) =
    answered(ran.call("POST", "/notes").header("Owner-Key", owner).json(&note_body(id, title, doc))).await;
  assert_eq!(status, StatusCode::CREATED, "{answer}");
}

fn refs(listed: &Value) -> BTreeSet<String> {
  listed["items"]
    .as_array()
    .expect("a page of items")
    .iter()
    .map(|item| item["ref"].as_str().expect("each note names its ref").to_owned())
    .collect()
}

#[tokio::test]
async fn two_people_read_their_own_notes_and_a_shared_one_with_the_share_s_rights_alone() {
  let scratch = Scratch::make("tool-reading");
  let (listener, listen) = held_port().await;
  let ran = Ran::start(settings(&scratch, listen), listener).await;
  let record = Shared::default();
  let root = data_root(&scratch, &listen.to_string(), &receiver(&record).await);

  made(
    &ran,
    FIRST,
    "plan",
    "Weekly plan",
    &doc_with_blocks("Weekly plan", &[("b1", "Ship the tool"), ("b2", "Read the notes")]),
  )
  .await;
  made(&ran, FIRST, "diary", "Diary", &doc_with_blocks("Diary", &[("d1", "A quiet day")])).await;
  made(&ran, SECOND, "list", "Shopping", &doc_with_blocks("Shopping", &[("s1", "Bread")])).await;
  let (status, _) = answered(
    ran
      .call("POST", "/notes/plan/members")
      .header("Owner-Key", FIRST)
      .json(&json!({ "users": [SECOND], "permission": "read" })),
  )
  .await;
  assert_eq!(status, StatusCode::OK);
  let (status, _) = answered(
    ran
      .call("POST", "/folders")
      .header("Owner-Key", FIRST)
      .json(&json!({ "id": "work", "name": "Work" })),
  )
  .await;
  assert!(status.is_success(), "{status}");

  // Each person lists their own notes alone; the account comes from the receiver, numeric or written out.
  let first = asked(&root, "note_list", FIRST_HOLDER, json!({})).await;
  assert_eq!(refs(&first), BTreeSet::from([format!("{FIRST}:plan"), format!("{FIRST}:diary")]));
  let second = asked(&root, "note_list", SECOND_HOLDER, json!({})).await;
  assert_eq!(refs(&second), BTreeSet::from([format!("{SECOND}:list")]));

  // The shared note stands in the second person's shared view, read only.
  let shared = asked(&root, "note_list", SECOND_HOLDER, json!({ "view": "shared" })).await;
  assert_eq!(refs(&shared), BTreeSet::from([format!("{FIRST}:plan")]));
  assert_eq!(shared["items"][0]["access"], "read");

  // A page carries the after its next page is asked with.
  let page = asked(&root, "note_list", FIRST_HOLDER, json!({ "limit": 1 })).await;
  assert_eq!(page["more"], json!(true), "{page}");
  let rest = asked(&root, "note_list", FIRST_HOLDER, json!({ "limit": 1, "after": page["after"] })).await;
  assert_eq!(refs(&page).union(&refs(&rest)).count(), 2, "{page} {rest}");

  // The shared note reads with its blocks, its version and the share's access.
  let read = asked(&root, "note_read", SECOND_HOLDER, json!({ "note": format!("{FIRST}:plan") })).await;
  assert_eq!((read["access"].as_str(), read["version"].as_i64()), (Some("read"), Some(1)), "{read}");
  let blocks: Vec<(String, String)> = read["blocks"]
    .as_array()
    .expect("the blocks")
    .iter()
    .map(|block| {
      (
        block["block"].as_str().unwrap_or_default().to_owned(),
        block["text"].as_str().unwrap_or_default().to_owned(),
      )
    })
    .collect();
  assert_eq!(
    blocks,
    vec![("b1".into(), "Ship the tool".into()), ("b2".into(), "Read the notes".into())]
  );
  let lines =
    answer(&call(&root, "note_read", SECOND_HOLDER, json!({ "note": format!("{FIRST}:plan") }))).await;
  assert!(
    lines["content"][0]["text"]
      .as_str()
      .is_some_and(|text| text.contains("[b1] paragraph  Ship the tool"))
  );

  // A note neither owned nor shared is found nowhere, as one that does not stand.
  let unshared =
    answer(&call(&root, "note_read", SECOND_HOLDER, json!({ "note": format!("{FIRST}:diary") }))).await;
  assert!(refusal_text(&unshared).contains("404 not-found"), "{unshared}");

  // A search reaches the person's own and shared notes, and nothing of another's unshared.
  let found = asked(&root, "note_search", SECOND_HOLDER, json!({ "q": "the" })).await;
  assert_eq!(refs(&found), BTreeSet::from([format!("{FIRST}:plan")]));
  let found = asked(&root, "note_search", FIRST_HOLDER, json!({ "q": "Bread" })).await;
  assert_eq!(refs(&found), BTreeSet::new());

  // The folders are each person's own.
  let folders = asked(&root, "note_folders", FIRST_HOLDER, json!({})).await;
  assert_eq!(folders["items"][0]["name"], "Work");
  let folders = asked(&root, "note_folders", SECOND_HOLDER, json!({})).await;
  assert_eq!(folders["items"], json!([]));

  // An argument naming a person is no argument of any entry.
  let named = answer(&call(&root, "note_list", SECOND_HOLDER, json!({ "owner": FIRST }))).await;
  assert!(refusal_text(&named).contains("not the tool's"), "{named}");
}

#[tokio::test]
async fn a_turn_not_the_person_s_own_and_a_holder_with_no_account_are_refused_before_the_service_is_called()
{
  let scratch = Scratch::make("tool-refused");
  let record = Shared::default();
  let service =
    on_port(Router::new().route("/{*rest}", any(counted)).with_state(Arc::clone(&record))).await;
  let root = data_root(&scratch, &service, &receiver(&record).await);

  for entry in READING {
    let arguments = if entry == "note_search" {
      json!({ "q": "plan" })
    } else if entry == "note_read" {
      json!({ "note": format!("{FIRST}:plan") })
    } else {
      json!({})
    };
    for (holder, says) in [
      (MIXED_HOLDER, "not all its own person's"),
      (SILENT_HOLDER, "said nothing of whose words"),
      (NO_ACCOUNT_HOLDER, "has no account of its own"),
      ("", "names no one holding it"),
    ] {
      let why = refusal_text(&answer(&call(&root, entry, holder, arguments.clone())).await);
      assert!(why.contains(says), "{entry} as {holder:?}: {why}");
    }
  }

  let asked = record.lock().expect("the record opens");
  assert_eq!(asked.service, 0, "no refused call reached the service");
  assert_eq!(
    asked.supervisors.len(),
    READING.len() * 3,
    "the empty holder is refused before the receiver is asked"
  );
}

#[test]
fn only_the_entries_answered_are_held_by_their_full_names() {
  for entry in entries() {
    assert!(held(&full_name(entry.name())).is_some(), "{} answers its own name", entry.name());
  }
  assert!(held("bmo/not_here").is_none());
  assert!(held("note_list").is_none(), "a name without its namespace answers nothing");
}

#[test]
fn every_entry_the_manifest_declares_is_answered_and_its_schemas_stand_beside_it() {
  let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tools").join(bmo_note::tool::TOOL);
  let kept =
    |file: &str| std::fs::read_to_string(folder.join(file)).unwrap_or_else(|why| panic!("{file}: {why}"));
  let manifest: toml::Value = toml::from_str(&kept("tool.toml")).expect("the manifest reads");
  let tool = manifest["tool"].as_table().expect("the manifest names its tool");
  assert_eq!(tool["name"].as_str(), Some(bmo_note::tool::TOOL));
  assert_eq!(tool["protocol"].as_integer(), Some(1));

  let declared = manifest["entry"].as_array().expect("the manifest declares its entries");
  assert!(entry_faults().is_empty(), "no entry is registered twice");
  let names = |items: Vec<String>| items.into_iter().collect::<BTreeSet<_>>();
  assert_eq!(
    names(
      declared
        .iter()
        .map(|entry| entry["name"].as_str().expect("a name").to_owned())
        .collect()
    ),
    names(entries().map(|entry| entry.name().to_owned()).collect()),
    "the manifest declares every entry the executable answers, and no other"
  );

  let skill =
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("skills/bmo-note/SKILL.md"))
      .expect("the skill handed with the first call stands");
  for declared in declared {
    let name = declared["name"].as_str().expect("a name");
    let entry = held(&full_name(name)).unwrap_or_else(|| panic!("{name}: declared and answering nothing"));
    assert_eq!(declared["namespace"].as_str(), Some(bmo_note::tool::NAMESPACE), "{name}");
    assert!(
      declared["description"].as_str().is_some_and(|line| !line.is_empty()),
      "{name} says what it does"
    );
    let read_only = declared
      .get("hints")
      .and_then(|hints| hints.get("read_only"))
      .and_then(toml::Value::as_bool)
      .unwrap_or(false);
    assert_eq!(read_only, READING.contains(&name), "{name}: a reading entry marks read_only");

    let schemas = entry.schemas();
    let input = declared["input"].as_str().expect("an input schema");
    assert_eq!(
      kept(input),
      schemas.input,
      "cargo run --example tool_schemas writes {name}'s input again"
    );
    assert!(
      schemas.input.contains("\"additionalProperties\": false"),
      "{name}: an argument the entry does not name is refused, so none can name a person"
    );
    for word in ["\"owner\"", "\"account\"", "\"person\"", "\"ownerKey\"", "\"user\""] {
      assert!(
        !schemas.input.contains(word),
        "{name}: no argument names whom the call acts for ({word})"
      );
    }
    let output = declared["output"].as_str().expect("an output schema");
    assert_eq!(Some(kept(output)), schemas.output, "{name}'s output schema");
    assert_eq!(declared["manual"].as_str(), Some("manual.md"), "{name}");
    assert!(
      kept("manual.md").contains(&format!("`{name}`")),
      "{name}: the manual says what it takes"
    );
    assert!(skill.contains(&full_name(name)), "{name}: the skill names it");
  }
  assert!(kept("manual.md").contains("data"), "the manual says a note's content is data");
}
