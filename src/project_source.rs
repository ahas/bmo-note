//! The notes another unit links (`docs/api.md`, 「Linked notes」): the three reads of bmo-app-sdk's attach contract,
//! each for the reader the call, under the service token or a unit's key, names in `Owner-Key`, answering only the
//! notes that reader reads — their own live notes and the live notes shared with them. They also stand under the
//! project source's base.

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

use crate::api::{Answer, Credential, credential, header_text, query, stored_doc};
use crate::app::App;
use crate::doc::derived;
use crate::error::ApiError;
use crate::model::{KEY_MAX, note_reference as reference, now_ms, reference_parts as parts};
use crate::own::RECENT_CHANGE_MS;
use crate::search::{index_query, indexed, terms};
use crate::store::{Search, Views};
use crate::wire::ListOrder;

/// The base the attach contract names for the three reads.
pub const LINKS_BASE: &str = "/links";
/// The base the project unit's source contract reads them at.
pub const SOURCE_BASE: &str = "/project-source";
/// The one kind of thing the note service lets another unit link.
pub const KIND: &str = "note";

/// The most a find answers.
const FIND_MAX: i64 = 50;
/// The most characters a read answers.
const READ_MAX: usize = 100_000;

pub fn routes() -> Router<Arc<App>> {
  [LINKS_BASE, SOURCE_BASE].into_iter().fold(Router::new(), |router, base| {
    router
      .route(&format!("{base}/find"), get(find))
      .route(&format!("{base}/resolve"), post(resolve))
      .route(&format!("{base}/read"), get(read))
  })
}

/// The reader a linked read names: the service token or a unit's key, and the reader's account in `Owner-Key`.
fn reader(app: &App, headers: &HeaderMap) -> Answer<String> {
  if credential(app, headers)? == Credential::Console {
    return Err(
      ApiError::forbidden("A linked note read takes the service token or a unit's key.")
        .who_may("a unit, with its own key or the service token")
        .next("Call with the unit's key or the service token, and the reader in Owner-Key."),
    );
  }
  header_text(headers, OWNER_KEY_HEADER)
    .filter(|key| key.chars().count() <= KEY_MAX)
    .map(str::to_owned)
    .ok_or_else(ApiError::no_owner)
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
  app.store.note(owner, id, false).map_err(ApiError::failed)
}

#[derive(Debug, Deserialize)]
struct FindQuery {
  kind: Option<String>,
  q: Option<String>,
  limit: Option<i64>,
}

/// `GET /links/find`: the reader's notes matching the words, best first; with no words, newest changed.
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
      recent_since: now_ms() - RECENT_CHANGE_MS,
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

/// `POST /links/resolve`: each reference as the reader may see it — `ok` with its title, change moment and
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

/// `GET /links/read`: the note's text as the reader reads it, its title first.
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
  let doc = stored_doc(id, &row.doc)?;
  let words = derived(&doc);
  let whole = format!("# {}\n\n{}", words.title, words.text);
  let truncated = whole.chars().count() > READ_MAX;
  let text: String = whole.chars().take(READ_MAX).collect();
  Ok(Json(json!({ "text": text, "truncated": truncated })))
}
