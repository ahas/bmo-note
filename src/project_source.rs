//! The note service as a project's source (`docs/api.md`, 「As a project's source」): the three reads bmo-project's
//! source contract asks, each for the reader its service-token call names in `Owner-Key`, answering only the notes
//! that reader reads — their own live notes and the live notes shared with them.

use std::sync::Arc;

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Json;
use axum::routing::{get, post};
use bmo_console_face::OWNER_KEY_HEADER;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{Answer, credential, query};
use crate::app::App;
use crate::doc::{derived, parsed};
use crate::error::ApiError;
use crate::model::now_ms;
use crate::search::{index_query, indexed, terms};
use crate::store::{Search, Views};
use crate::wire::ListOrder;

/// The base the three reads stand under.
pub const BASE: &str = "/project-source";
/// The one kind of thing the note service lets a project link.
pub const KIND: &str = "note";

/// The most a find answers.
const FIND_MAX: i64 = 50;
/// The most characters a read answers.
const READ_MAX: usize = 100_000;

pub fn routes() -> Router<Arc<App>> {
  Router::new()
    .route(&format!("{BASE}/find"), get(find))
    .route(&format!("{BASE}/resolve"), post(resolve))
    .route(&format!("{BASE}/read"), get(read))
}

/// The reader a source call names: the service token, and the reader's account in `Owner-Key`.
fn reader(app: &App, headers: &HeaderMap) -> Answer<String> {
  if !credential(app, headers)? {
    return Err(
      ApiError::forbidden("A project source read takes the service token.")
        .who_may("bmo-project, with the service token")
        .next("Call with the service token and the reader in Owner-Key."),
    );
  }
  headers
    .get(OWNER_KEY_HEADER)
    .and_then(|value| value.to_str().ok())
    .map(str::trim)
    .filter(|key| !key.is_empty() && key.chars().count() <= 200)
    .map(str::to_owned)
    .ok_or_else(ApiError::no_owner)
}

/// A note's reference as a project keeps it: its owner's account and its id, `<owner>:<id>`.
fn reference(owner: &str, id: &str) -> String {
  format!("{owner}:{id}")
}

fn parts(reference: &str) -> Option<(&str, &str)> {
  reference.split_once(':').filter(|(owner, id)| !owner.is_empty() && !id.is_empty())
}

/// The console path that opens a note for the reader.
fn path_of(reader: &str, owner: &str, id: &str) -> String {
  if owner == reader {
    format!("/note/{id}")
  } else {
    format!("/note/{id}?owner={owner}")
  }
}

/// The note's stored document and metadata where `reader` reads it live, none otherwise.
fn readable(app: &App, reader: &str, owner: &str, id: &str) -> Answer<Option<crate::store::Row>> {
  if owner != reader && app.store.permission(owner, id, reader).map_err(ApiError::failed)?.is_none() {
    return Ok(None);
  }
  app.store.note(owner, id, Some(false)).map_err(ApiError::failed)
}

#[derive(Debug, Deserialize)]
struct FindQuery {
  kind: Option<String>,
  q: Option<String>,
  limit: Option<i64>,
}

/// `GET /project-source/find`: the reader's notes matching the words, best first; with no words, newest changed.
async fn find(
  State(app): State<Arc<App>>,
  headers: HeaderMap,
  given: Result<Query<FindQuery>, QueryRejection>,
) -> Answer<Json<Value>> {
  let reader = reader(&app, &headers)?;
  let given = query(given)?;
  let limit = given.limit.unwrap_or(20).clamp(1, FIND_MAX);
  if given.kind.as_deref().is_some_and(|kind| kind != KIND) {
    return Ok(Json(json!({ "items": [] })));
  }
  let words = given.q.as_deref().unwrap_or("").trim().to_owned();
  let asked = terms(&words);
  let metas = if asked.is_empty() {
    app
      .store
      .list(&reader, false, None, ListOrder::Changed, None, limit)
      .map_err(ApiError::failed)?
      .0
  } else {
    let search = Search {
      account: reader.clone(),
      views: Views {
        mine: true,
        shared: true,
        trash: false,
      },
      index_query: index_query(&asked, false),
      short_terms: asked.iter().filter(|term| !indexed(term)).cloned().collect(),
      title_only: false,
      since: None,
      order: Default::default(),
      recent_since: now_ms() - 7 * 24 * 60 * 60 * 1000,
      offset: 0,
      limit,
    };
    app
      .store
      .search(&search)
      .map_err(ApiError::failed)?
      .0
      .into_iter()
      .map(|found| found.meta)
      .collect()
  };
  let items: Vec<Value> = metas
    .into_iter()
    .map(|meta| json!({ "ref": reference(&meta.owner, &meta.id), "title": meta.title }))
    .collect();
  Ok(Json(json!({ "items": items })))
}

#[derive(Debug, Deserialize)]
struct Resolving {
  refs: Vec<String>,
}

/// `POST /project-source/resolve`: each reference as the reader may see it — `ok` with its title, change moment and
/// the path that opens it, `gone` for the reader's own note that no longer lives, `refused` for any other.
async fn resolve(
  State(app): State<Arc<App>>,
  headers: HeaderMap,
  Json(body): Json<Resolving>,
) -> Answer<Json<Value>> {
  let reader = reader(&app, &headers)?;
  let mut items = Vec::new();
  for asked in body.refs.iter().take(200) {
    let answer = match parts(asked) {
      None => json!({ "ref": asked, "state": "gone" }),
      Some((owner, id)) => match readable(&app, &reader, owner, id)? {
        Some(row) => {
          let answer = json!({
            "ref": asked,
            "state": "ok",
            "title": row.meta.title,
            "icon": "i-material-symbols-description-outline",
            "changedAt": row.meta.changed_at,
            "path": path_of(&reader, owner, id),
          });
          answer
        }
        None if owner == reader => json!({ "ref": asked, "state": "gone" }),
        None => json!({ "ref": asked, "state": "refused" }),
      },
    };
    items.push(answer);
  }
  Ok(Json(json!({ "items": items })))
}

#[derive(Debug, Deserialize)]
struct ReadQuery {
  #[serde(rename = "ref")]
  reference: String,
}

/// `GET /project-source/read`: the note's text as the reader reads it, its title first.
async fn read(
  State(app): State<Arc<App>>,
  headers: HeaderMap,
  given: Result<Query<ReadQuery>, QueryRejection>,
) -> Answer<Json<Value>> {
  let reader = reader(&app, &headers)?;
  let given = query(given)?;
  let refused = || {
    ApiError::forbidden("The note does not stand open to the reader.")
      .who_may("its owner and the members it is shared with")
  };
  let (owner, id) = parts(&given.reference).ok_or_else(refused)?;
  let row = readable(&app, &reader, owner, id)?.ok_or_else(refused)?;
  let doc = parsed(&row.doc).ok_or_else(|| ApiError::failed("The note's document does not read."))?;
  let words = derived(&doc);
  let whole = format!("# {}\n\n{}", words.title, words.text);
  let truncated = whole.chars().count() > READ_MAX;
  let text: String = whole.chars().take(READ_MAX).collect();
  Ok(Json(json!({ "text": text, "truncated": truncated })))
}
