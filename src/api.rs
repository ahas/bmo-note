//! The routes (`docs/api.md`): who calls (the service token, the console's credential with the reader's
//! key and role, or a unit's own key) and what they reach of a note, the notes, the event stream and the health, beside the
//! sharing routes (`crate::share`) and the console face (`docs/api.md`, 「Console」).

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::DefaultBodyLimit;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware;
use axum::response::sse::{Event as Sent, KeepAlive, Sse};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, post, put};
use bmo_console_face::{ConsoleFace, OWNER_KEY_HEADER, OWNER_ROLE_HEADER};
use futures_util::{StreamExt, stream};
use serde::de::DeserializeOwned;

use crate::app::App;
use crate::callers;
use crate::comments;
use crate::doc::{ChangeRefusal, changed, checked, derived, parsed, titled, unread, without_comments};
use crate::error::ApiError;
use crate::events::Record;
use crate::model::{
  KEY_MAX, clean_icon, clean_title, fresh_id, makeable_id, now_ms, parse_list_cursor, valid_blob_id,
};
use crate::own;
use crate::relations;
use crate::share;
use crate::store::{Copied, Row, Saved, Written, held_by};
use crate::wire::{
  Access, DeleteQuery, EventsQuery, Health, NewCopy, NewNote, Note, NoteChanged, NoteChanges, NoteEvent,
  NoteIcon, NoteMeta, NoteQuery, NoteSave, NotesQuery, Page, ReadQuery, StreamEvent,
};

/// The most block changes one call carries.
const CHANGES_MAX: usize = 200;

/// The most rows and events one page holds.
pub const PAGE_MAX: i64 = 200;

/// The cache line of a stored image, whose key never names other bytes.
const KEPT_FOR_GOOD: &str = "private, max-age=31536000, immutable";

/// How often a comment line keeps a stream open.
const KEEP_OPEN: StdDuration = StdDuration::from_secs(15);

pub(crate) type Answer<T> = Result<T, ApiError>;

/// Every route, the unknown ones answered `no-route`: the health, the event stream, which judges its own caller,
/// the routes the screens call under the console face's guard, and the face's own routes, where a face stands
/// (`docs/api.md`, 「Console」).
pub fn router(app: Arc<App>, face: Option<ConsoleFace>) -> Router {
  let screens = screens();
  let screens = match &face {
    Some(face) => face.guard_screens(screens),
    None => screens,
  };
  let mut routes = Router::new()
    .route("/health", get(health))
    .route("/events", get(events))
    .merge(screens)
    .merge(crate::removal::routes());
  routes = routes.route_layer(middleware::from_fn_with_state(Arc::clone(&app), callers::admit));
  if let Some(face) = &face {
    routes = routes.merge(face.router());
  }
  // A body is read whole up to the larger cap and a little room for the JSON around a document; the
  // routes refuse past their own caps in the platform's shape.
  let notes = &app.settings.notes;
  let body_room = notes.max_doc_bytes.max(notes.max_blob_bytes) + 64 * 1024;
  routes
    .layer(DefaultBodyLimit::max(body_room))
    .fallback(|| async { ApiError::no_route() })
    .method_not_allowed_fallback(|| async { ApiError::no_route() })
    .with_state(app)
}

/// The routes that act for a reader, which the screens call.
fn screens() -> Router<Arc<App>> {
  Router::new()
    .route("/notes", get(list_notes).post(create_note))
    .route("/notes/{noteId}", get(read_note).patch(save_note).delete(delete_note))
    .route("/notes/{noteId}/blobs/{blobId}", get(read_blob).put(put_blob))
    .route("/notes/{noteId}/changes", post(change_note))
    .route("/notes/{noteId}/icon", put(write_icon))
    .route("/notes/{noteId}/duplicate", post(duplicate_note))
    .route("/notes/{noteId}/backlinks", get(backlinks))
    .merge(comments::routes())
    .merge(crate::agent::routes())
    .merge(crate::folders::routes())
    .merge(own::routes())
    .merge(share::routes())
    .merge(crate::project_source::routes())
    .merge(crate::people::routes())
}

/// Who calls.
#[derive(Clone, Debug)]
pub(crate) struct Caller {
  /// A service-token call acting for the account its `owner` names, rather than for a reader named in
  /// `Owner-Key`.
  pub service: bool,
  /// The account the call answers for: the reader's key, or the service token's `owner`.
  pub owner: String,
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
  headers
    .get(header::AUTHORIZATION)?
    .to_str()
    .ok()?
    .strip_prefix("Bearer ")
    .map(str::trim)
}

pub(crate) fn header_text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
  headers.get(name)?.to_str().ok().map(str::trim).filter(|value| !value.is_empty())
}

/// Whether the call's `Owner-Role` names the platform administrator; the caller settles whose word it is.
pub(crate) fn names_administrator(headers: &HeaderMap) -> bool {
  header_text(headers, OWNER_ROLE_HEADER) == Some("administrator")
}

/// Whose credential a call carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Credential {
  Service,
  Console,
  /// Neither token: a unit's own key, which the admission before every route judges (`crate::callers`).
  Key(String),
}

/// The credential the call carries, else 401: a bearer that is neither token is a key only where an account
/// service is named to answer for it.
pub(crate) fn credential(app: &App, headers: &HeaderMap) -> Answer<Credential> {
  let given = bearer(headers).filter(|given| !given.is_empty()).ok_or_else(ApiError::unauthorized)?;
  let server = &app.settings.server.token;
  let console = &app.settings.console.token;
  if !server.is_empty() && given == server {
    Ok(Credential::Service)
  } else if !console.is_empty() && given == console {
    Ok(Credential::Console)
  } else if !app.settings.accounts.address.trim().is_empty() {
    Ok(Credential::Key(given.to_owned()))
  } else {
    Err(ApiError::unauthorized())
  }
}

/// The account a route of the screens answers for: the reader's key on a console call and on any other call
/// naming a reader in `Owner-Key`, the named `owner` on a service-token call naming none.
pub(crate) fn caller(app: &App, headers: &HeaderMap, owner: Option<String>) -> Answer<Caller> {
  let service = credential(app, headers)? == Credential::Service;
  // Only a call with no Owner-Key at all acts as the owner it names: one carrying a key that does not read is
  // refused below, never taken as the owner's own.
  if service && !headers.contains_key(OWNER_KEY_HEADER) {
    let owner = owner.map(|owner| owner.trim().to_owned()).filter(|owner| !owner.is_empty());
    let owner = owner.ok_or_else(ApiError::no_owner)?;
    if owner.chars().count() > KEY_MAX {
      return Err(ApiError::no_owner());
    }
    return Ok(Caller {
      service: true,
      owner,
    });
  }
  // The console face's guard has held a console call to the manifest's role and owner key, and a call under the
  // service token or a unit's key names its reader itself; either way the key names the account, and `owner` the
  // note's owner.
  let key = header_text(headers, OWNER_KEY_HEADER)
    .ok_or_else(|| {
      ApiError::forbidden("The call carries no Owner-Key.")
        .who_may("a console call naming the signed-in person's account in Owner-Key")
        .next("Call through the console with the reader's Owner-Key, or with the service token and an owner query.")
    })?;
  if key.chars().count() > KEY_MAX {
    return Err(
      ApiError::forbidden("The Owner-Key is longer than 200 characters.")
        .who_may("a console call whose Owner-Key is an account's key of at most 200 characters")
        .next("Name the account's own key in Owner-Key."),
    );
  }
  Ok(Caller {
    service: false,
    owner: key.to_owned(),
  })
}

/// The note a route of one note reaches: the account it belongs to, and what the caller holds of it.
#[derive(Clone, Debug)]
pub struct Reach {
  /// The account the note belongs to.
  pub owner: String,
  /// The account the call answers for: the reader, or the service token's `owner`.
  pub account: String,
  pub access: Access,
}

impl Reach {
  /// Refuses a caller whose share does not open the note's writes.
  pub fn writes(&self) -> Answer<()> {
    if self.access.writes() {
      Ok(())
    } else {
      Err(
        ApiError::forbidden("The note is shared with the caller to read only.")
          .who_may("the note's owner, and members the note is shared with to edit")
          .next(
            "Ask the note's owner to share it with you to edit, or duplicate it and write in your copy.",
          ),
      )
    }
  }

  /// Refuses a member: what follows is the owner's alone.
  pub fn owns(&self) -> Answer<()> {
    if self.access == Access::Owner {
      Ok(())
    } else {
      Err(
        ApiError::forbidden("Only the note's owner does this.")
          .who_may("the note's owner")
          .next("Ask the note's owner to do it, or duplicate the note and do it on your copy."),
      )
    }
  }

  /// The note's metadata as the caller holds it: a member is told nothing of the owner's folders.
  pub fn held(&self, meta: NoteMeta) -> NoteMeta {
    held_by(meta, self.access)
  }
}

/// What a call reaches of note `note`. A service-token call acts for the `owner` it names. A console call
/// reaches the reader's own note, or, naming another account with `owner`, that account's note where it
/// lives and is shared with the reader; anything else of another's stands as no note at all (`docs/api.md`,
/// 「Sharing」).
pub(crate) fn reach(app: &App, headers: &HeaderMap, owner: Option<String>, note: &str) -> Answer<Reach> {
  let named = owner.as_deref().map(str::trim).filter(|named| !named.is_empty()).map(str::to_owned);
  let caller = caller(app, headers, owner)?;
  let own = Reach {
    owner: caller.owner.clone(),
    account: caller.owner.clone(),
    access: Access::Owner,
  };
  let Some(named) = named.filter(|named| !caller.service && *named != caller.owner) else {
    return Ok(own);
  };
  match app.store.permission(&named, note, &caller.owner).map_err(ApiError::failed)? {
    Some(permission) => Ok(Reach {
      owner: named,
      account: caller.owner,
      access: permission.access(),
    }),
    None => Err(ApiError::not_found(format!("No note {note} stands."))),
  }
}

/// The accounts an event of `owner`'s note `note` reaches: the owner and whoever it is shared with.
pub(crate) fn audience(app: &App, owner: &str, note: &str) -> Answer<Vec<String>> {
  let members = app.store.members(owner, note).map_err(ApiError::failed)?;
  Ok(
    std::iter::once(owner.to_owned())
      .chain(members.into_iter().map(|member| member.user))
      .collect(),
  )
}

/// A note's event published to `audience`.
pub(crate) fn publish_note(app: &App, kind: &str, owner: &str, note: &str, audience: Vec<String>) {
  let data = NoteEvent {
    note_id: note.to_owned(),
    owner: owner.to_owned(),
    version: None,
  };
  app.events.publish(kind, data, audience);
}

/// A note's `note.saved` published to `audience`, with the version it now stands at, so an open screen tells
/// its own save from another writer's.
pub(crate) fn publish_saved(app: &App, owner: &str, note: &str, version: i64, audience: Vec<String>) {
  let data = NoteEvent {
    note_id: note.to_owned(),
    owner: owner.to_owned(),
    version: Some(version),
  };
  app.events.publish("note.saved", data, audience);
}

/// The caller of the event stream: the service token reads every one, a console reader its own, and the console's
/// own read, which names no reader, every one where the account service says `system:root` views the stream, and a
/// console reader's own where the account service says its key's person owns their account realm, refused 403
/// where it says no or does not answer (`docs/api.md`, 「Events the note service publishes」). A unit's key naming
/// no reader was let in as viewing the whole stream. `Owner-Role` is not read.
async fn stream_caller(app: &App, headers: &HeaderMap) -> Answer<Caller> {
  let nobody = !headers.contains_key(OWNER_KEY_HEADER);
  let all = match credential(app, headers)? {
    Credential::Service => true,
    Credential::Console => nobody && relations::root_views_stream(app).await,
    Credential::Key(_) => nobody,
  };
  if all {
    return Ok(Caller {
      service: true,
      owner: String::new(),
    });
  }
  let reader = caller(app, headers, None)?;
  if !relations::owns_own_account(app, &reader.owner).await {
    return Err(
      ApiError::forbidden("The account named in Owner-Key holds no relation the event stream gives it.")
        .who_may("a person the account service names, with their own key")
        .next("Call with the signed-in person's account key in Owner-Key."),
    );
  }
  Ok(reader)
}

pub(crate) fn query<T: DeserializeOwned>(given: Result<Query<T>, QueryRejection>) -> Answer<T> {
  given.map(|Query(query)| query).map_err(|why| ApiError::bad_request(why.body_text()))
}

pub(crate) fn body<T: DeserializeOwned>(bytes: &Bytes) -> Answer<T> {
  serde_json::from_slice(bytes)
    .map_err(|why| ApiError::bad_request(format!("The body does not read: {why}")))
}

// ---------------------------------------------------------------------------------------------------------
// Health

async fn health(State(app): State<Arc<App>>, headers: HeaderMap) -> Answer<Json<Health>> {
  credential(&app, &headers)?;
  let foreign = app.store.foreign_documents();
  let reason = (foreign > 0).then(|| {
    format!("{foreign} notes hold documents of the earlier editor; the migration has not converted them.")
  });
  Ok(Json(Health {
    ready: reason.is_none(),
    reason,
    version: crate::VERSION.to_owned(),
  }))
}

/// The document a stored note holds, as a read answers it; a document of another format is the
/// migration's to convert, and no screen can open it.
pub(crate) fn stored_doc(note: &str, bytes: &[u8]) -> Answer<serde_json::Value> {
  parsed(bytes).map_err(|why| ApiError::failed(unread(note, &why)))
}

// ---------------------------------------------------------------------------------------------------------
// The notes

pub(crate) fn limit_of(given: Option<i64>) -> Answer<i64> {
  let limit = given.unwrap_or(50);
  if !(1..=PAGE_MAX).contains(&limit) {
    return Err(ApiError::bad_request(format!("limit is 1 to {PAGE_MAX}")));
  }
  Ok(limit)
}

async fn list_notes(
  State(app): State<Arc<App>>,
  headers: HeaderMap,
  given: Result<Query<NotesQuery>, QueryRejection>,
) -> Answer<Json<Page<NoteMeta>>> {
  let given = query(given)?;
  let caller = caller(&app, &headers, given.owner)?;
  let limit = limit_of(given.limit)?;
  let deleted = given.deleted.unwrap_or(false);
  let shared = given.shared.unwrap_or(false);
  if shared && deleted {
    return Err(ApiError::bad_request(
      "The shared view holds no trash: name deleted or shared, not both.",
    ));
  }
  let folder = given.folder.as_deref().map(str::trim);
  if folder.is_some() && (shared || deleted) {
    return Err(ApiError::bad_request("A folder narrows the caller's own live notes alone."));
  }
  if let Some(folder) = folder.filter(|folder| !folder.is_empty())
    && !app.store.has_folder(&caller.owner, folder).map_err(ApiError::failed)?
  {
    return Err(ApiError::no_folder(folder));
  }
  let order = given.sort.unwrap_or_default();
  let after = match given.after.as_deref() {
    None => None,
    Some(after) => Some(parse_list_cursor(order, after, shared).ok_or_else(|| {
      ApiError::bad_request("after is the last row's key in the order named and its id, joined by colons.")
    })?),
  };
  let (items, more) = if shared {
    app.store.list_shared(&caller.owner, order, after.as_ref(), limit)
  } else {
    app.store.list(&caller.owner, deleted, folder, order, after.as_ref(), limit)
  }
  .map_err(ApiError::failed)?;
  Ok(Json(Page { items, more }))
}

async fn create_note(
  State(app): State<Arc<App>>,
  headers: HeaderMap,
  given_query: Result<Query<NoteQuery>, QueryRejection>,
  bytes: Bytes,
) -> Answer<Response> {
  let caller = caller(&app, &headers, query(given_query)?.owner)?;
  let given: NewNote = body(&bytes)?;
  let id = new_id(given.id.as_deref())?;
  let doc = checked(&given.doc, app.settings.notes.max_doc_bytes)?;
  let said = derived(&given.doc);
  let folder = given.folder.as_deref().map(str::trim).filter(|folder| !folder.is_empty());
  if let Some(folder) = folder
    && !app.store.has_folder(&caller.owner, folder).map_err(ApiError::failed)?
  {
    return Err(ApiError::no_folder(folder));
  }
  let at = now_ms();
  let (meta, made) = app
    .store
    .create(&caller.owner, &id, &doc, &said, folder, at)
    .map_err(ApiError::failed)?;
  if made {
    publish_saved(&app, &caller.owner, &id, meta.version, vec![caller.owner.clone()]);
  }
  let status = if made { StatusCode::CREATED } else { StatusCode::OK };
  Ok(json_answer(status, meta))
}

async fn read_note(
  State(app): State<Arc<App>>,
  headers: HeaderMap,
  Path(id): Path<String>,
  given: Result<Query<ReadQuery>, QueryRejection>,
) -> Answer<Json<Note>> {
  let given = query(given)?;
  let reach = reach(&app, &headers, given.owner, &id)?;
  let deleted = given.deleted.unwrap_or(false);
  if deleted && reach.access != Access::Owner {
    return Err(ApiError::not_found(format!("No note {id} stands in the trash.")));
  }
  let row = app
    .store
    .note(&reach.owner, &id, deleted)
    .map_err(ApiError::failed)?
    .ok_or_else(|| ApiError::not_found(format!("No note {id} stands where it was asked for.")))?;
  if given.opened.unwrap_or(false) && !deleted {
    app
      .store
      .record_opened(&reach.account, &reach.owner, &id, now_ms())
      .map_err(ApiError::failed)?;
  }
  Ok(Json(Note {
    doc: stored_doc(&id, &row.doc)?,
    meta: reach.held(row.meta),
  }))
}

async fn save_note(
  State(app): State<Arc<App>>,
  headers: HeaderMap,
  Path(id): Path<String>,
  given_query: Result<Query<NoteQuery>, QueryRejection>,
  bytes: Bytes,
) -> Answer<Response> {
  let reach = reach(&app, &headers, query(given_query)?.owner, &id)?;
  reach.writes()?;
  let given: NoteSave = body(&bytes)?;
  if given.version < 1 {
    return Err(ApiError::bad_request("version is a whole number from 1."));
  }
  let restore = given.restore.unwrap_or(false);
  if restore {
    reach.owns()?;
  }
  let max = app.settings.notes.max_doc_bytes;
  let doc = match &given.doc {
    Some(doc) => Some((checked(doc, max)?, derived(doc))),
    None => None,
  };
  let at = now_ms();
  let audience = audience(&app, &reach.owner, &id)?;
  let written = doc.as_ref().map(|(bytes, said)| (bytes.as_slice(), said));
  let saved = app
    .store
    .save(&reach.owner, &id, written, given.version, restore, at)
    .map_err(ApiError::failed)?;
  let published = |kind: &str| publish_note(&app, kind, &reach.owner, &id, audience.clone());
  match saved {
    Saved::Unchanged(meta) => Ok(json_answer(StatusCode::OK, reach.held(meta))),
    Saved::Saved(meta) => {
      publish_saved(&app, &reach.owner, &id, meta.version, audience);
      Ok(json_answer(StatusCode::OK, reach.held(meta)))
    }
    Saved::Restored(meta) => {
      published("note.restored");
      Ok(json_answer(StatusCode::OK, reach.held(meta)))
    }
    Saved::Conflict(meta) => Ok(conflict_answer(&reach, meta)),
    Saved::Missing => Err(ApiError::not_found(format!("No note {id} stands."))),
    Saved::Trashed => Err(ApiError::trashed(&id)),
  }
}

/// Changes some of a live note's blocks, or its title, laid by the service on the stored document, from the
/// version the writer read and from no other (`docs/api.md`, 「Changing part of a note」).
async fn change_note(
  State(app): State<Arc<App>>,
  headers: HeaderMap,
  Path(id): Path<String>,
  given_query: Result<Query<NoteQuery>, QueryRejection>,
  bytes: Bytes,
) -> Answer<Response> {
  let reach = reach(&app, &headers, query(given_query)?.owner, &id)?;
  reach.writes()?;
  let given: NoteChanges = body(&bytes)?;
  if given.version < 1 {
    return Err(ApiError::bad_request("version is a whole number from 1."));
  }
  if given.title.is_none() && given.changes.is_empty() {
    return Err(ApiError::bad_request("A change names a title, one block change or more, or both."));
  }
  if given.changes.len() > CHANGES_MAX {
    return Err(ApiError::bad_request(format!("A call carries at most {CHANGES_MAX} block changes.")));
  }
  let title = given.title.as_deref().map(clean_title).transpose()?;
  let stored = live_note(&app, &reach.owner, &id)?;
  if given.version != stored.meta.version {
    return Ok(conflict_answer(&reach, stored.meta));
  }
  let (doc, blocks) =
    changed(&stored_doc(&id, &stored.doc)?, title.as_deref(), &given.changes, &mut fresh_id).map_err(
      |refusal| match refusal {
        ChangeRefusal::NoBlock(block) => ApiError::no_block(&block),
        ChangeRefusal::BadNode(why) => ApiError::bad_doc(why),
      },
    )?;
  let written = checked(&doc, app.settings.notes.max_doc_bytes)?;
  let said = derived(&doc);
  // The stored version is the one the change was laid on: a save landing between the read and this write holds
  // it up, and the write is then refused as from behind.
  let audience = audience(&app, &reach.owner, &id)?;
  let saved = app
    .store
    .save(&reach.owner, &id, Some((&written, &said)), stored.meta.version, false, now_ms())
    .map_err(ApiError::failed)?;
  match saved {
    Saved::Saved(meta) => {
      publish_saved(&app, &reach.owner, &id, meta.version, audience);
      let answer = NoteChanged {
        note: reach.held(meta),
        blocks,
      };
      Ok(json_answer(StatusCode::OK, answer))
    }
    Saved::Conflict(meta) => Ok(conflict_answer(&reach, meta)),
    Saved::Trashed => Err(ApiError::trashed(&id)),
    Saved::Missing | Saved::Unchanged(_) | Saved::Restored(_) => {
      Err(ApiError::not_found(format!("No note {id} stands.")))
    }
  }
}

async fn delete_note(
  State(app): State<Arc<App>>,
  headers: HeaderMap,
  Path(id): Path<String>,
  given: Result<Query<DeleteQuery>, QueryRejection>,
) -> Answer<Response> {
  let DeleteQuery { purge, owner } = query(given)?;
  let reach = reach(&app, &headers, owner, &id)?;
  reach.owns()?;
  let owner = reach.owner;
  if purge.unwrap_or(false) {
    // Whoever the note was shared with hears of its going, before the purge takes the shares.
    let audience = audience(&app, &owner, &id)?;
    let purged = app.store.purge(&owner, &id).map_err(ApiError::failed)?;
    if !purged {
      return Err(match app.store.meta(&owner, &id, false).map_err(ApiError::failed)? {
        Some(_) => ApiError::not_trashed(&id),
        None => ApiError::not_found(format!("No note {id} stands.")),
      });
    }
    publish_note(&app, "note.purged", &owner, &id, audience);
    return Ok(StatusCode::NO_CONTENT.into_response());
  }
  let audience = audience(&app, &owner, &id)?;
  let trashed = app.store.trash(&owner, &id, now_ms()).map_err(ApiError::failed)?;
  match trashed {
    Some(_) => {
      publish_note(&app, "note.trashed", &owner, &id, audience);
      Ok(StatusCode::NO_CONTENT.into_response())
    }
    // Already in the trash: the note stands where the call would have moved it.
    None if app.store.meta(&owner, &id, true).map_err(ApiError::failed)?.is_some() => {
      Ok(StatusCode::NO_CONTENT.into_response())
    }
    None => Err(ApiError::not_found(format!("No note {id} stands."))),
  }
}

/// The id a new note takes: the one the writer names, where a note can be made at it, else a fresh one.
fn new_id(given: Option<&str>) -> Answer<String> {
  match given {
    Some(id) if makeable_id(id) => Ok(id.to_owned()),
    Some(_) => Err(ApiError::bad_request(
      "The id is not 1 to 64 letters, digits, - and _, or names a route.",
    )),
    None => Ok(fresh_id()),
  }
}

/// The live note `owner` holds at `id`: refused as `trashed` where it rests in the trash, else not found.
pub(crate) fn live_note(app: &App, owner: &str, id: &str) -> Answer<Row> {
  if let Some(row) = app.store.note(owner, id, false).map_err(ApiError::failed)? {
    return Ok(row);
  }
  if app.store.meta(owner, id, true).map_err(ApiError::failed)?.is_some() {
    return Err(ApiError::trashed(id));
  }
  Err(ApiError::not_found(format!("No note {id} stands.")))
}

/// Refuses a write on a note standing in the trash.
pub(crate) fn refuse_trashed(meta: &NoteMeta) -> Answer<()> {
  match meta.deleted_at {
    Some(_) => Err(ApiError::trashed(&meta.id)),
    None => Ok(()),
  }
}

/// A conflict answered with the note as it stands, as a save's is.
fn conflict_answer(reach: &Reach, meta: NoteMeta) -> Response {
  let error = ApiError::version_conflict(format!("The note stands at version {}.", meta.version));
  let mut response = Json(serde_json::json!({
    "code": error.code,
    "error": error.error,
    "note": reach.held(meta),
  }))
  .into_response();
  *response.status_mut() = StatusCode::CONFLICT;
  response
}

/// A write beside the document answered: the note as it stands, or why it did not land.
fn written_answer(reach: &Reach, id: &str, written: Written) -> Answer<Response> {
  match written {
    Written::Done(meta) => Ok(json_answer(StatusCode::OK, reach.held(meta))),
    Written::Missing => Err(ApiError::not_found(format!("No note {id} stands."))),
    Written::Trashed => Err(ApiError::trashed(id)),
  }
}

async fn write_icon(
  State(app): State<Arc<App>>,
  headers: HeaderMap,
  Path(id): Path<String>,
  given_query: Result<Query<NoteQuery>, QueryRejection>,
  bytes: Bytes,
) -> Answer<Response> {
  let reach = reach(&app, &headers, query(given_query)?.owner, &id)?;
  reach.writes()?;
  let given: NoteIcon = body(&bytes)?;
  let icon = clean_icon(&given.icon)?;
  let audience = audience(&app, &reach.owner, &id)?;
  let written = app.store.set_icon(&reach.owner, &id, &icon).map_err(ApiError::failed)?;
  if let Written::Done(meta) = &written {
    publish_saved(&app, &reach.owner, &id, meta.version, audience);
  }
  written_answer(&reach, &id, written)
}

async fn duplicate_note(
  State(app): State<Arc<App>>,
  headers: HeaderMap,
  Path(id): Path<String>,
  given_query: Result<Query<NoteQuery>, QueryRejection>,
  bytes: Bytes,
) -> Answer<Response> {
  let reach = reach(&app, &headers, query(given_query)?.owner, &id)?;
  let given: NewCopy = body(&bytes)?;
  let copy = new_id(given.id.as_deref())?;
  let title = clean_title(&given.title)?;
  let source = app
    .store
    .note(&reach.owner, &id, false)
    .map_err(ApiError::failed)?
    .ok_or_else(|| ApiError::not_found(format!("No note {id} stands live.")))?;
  // The copy is the source's document under the copy's title, its comment marks taken off: a copy
  // carries no threads.
  let doc = titled(&without_comments(&stored_doc(&id, &source.doc)?), &title);
  let bytes = serde_json::to_vec(&doc).map_err(|why| ApiError::failed(why.to_string()))?;
  let copied = app
    .store
    .duplicate(&reach.owner, &id, &reach.account, &copy, &bytes, &derived(&doc), now_ms())
    .map_err(ApiError::failed)?;
  match copied {
    Copied::Made(meta) => {
      publish_saved(&app, &reach.account, &copy, meta.version, vec![reach.account.clone()]);
      Ok(json_answer(StatusCode::CREATED, meta))
    }
    Copied::Missing => Err(ApiError::not_found(format!("No note {id} stands live."))),
    Copied::Taken => Err(ApiError::bad_request(format!("The caller already holds a note at {copy}."))),
  }
}

async fn backlinks(
  State(app): State<Arc<App>>,
  headers: HeaderMap,
  Path(id): Path<String>,
  given: Result<Query<NoteQuery>, QueryRejection>,
) -> Answer<Json<Page<NoteMeta>>> {
  let reach = reach(&app, &headers, query(given)?.owner, &id)?;
  if app.store.meta(&reach.owner, &id, false).map_err(ApiError::failed)?.is_none() {
    return Err(ApiError::not_found(format!("No note {id} stands live.")));
  }
  let items = app.store.backlinks(&reach.account, &reach.owner, &id).map_err(ApiError::failed)?;
  Ok(Json(Page { items, more: false }))
}

// ---------------------------------------------------------------------------------------------------------
// The images of a note

async fn put_blob(
  State(app): State<Arc<App>>,
  Path((note, id)): Path<(String, String)>,
  given: Result<Query<NoteQuery>, QueryRejection>,
  request: Request,
) -> Answer<Response> {
  let headers = request.headers().clone();
  let reach = reach(&app, &headers, query(given)?.owner, &note)?;
  reach.writes()?;
  if !valid_blob_id(&id) {
    return Err(ApiError::bad_request("The blob id is not 1 to 128 letters, digits, -, _ and =."));
  }
  let mime = header_text(&headers, header::CONTENT_TYPE.as_str()).unwrap_or("");
  if !mime.starts_with("image/") {
    return Err(ApiError::bad_request("The body must name its type as an image."));
  }
  live_note(&app, &reach.owner, &note)?;
  // The body is read here, at the cap, so a store of the note's own account sees no more than the
  // cap's bytes and the refusal carries the store's code whatever the call declared.
  let max = app.settings.notes.max_blob_bytes;
  let bytes = axum::body::to_bytes(request.into_body(), max)
    .await
    .map_err(|_| ApiError::too_large(max))?;
  app
    .store
    .put_blob(&reach.owner, &note, &id, mime, &bytes, now_ms())
    .map_err(ApiError::failed)?;
  Ok(StatusCode::NO_CONTENT.into_response())
}

async fn read_blob(
  State(app): State<Arc<App>>,
  headers: HeaderMap,
  Path((note, id)): Path<(String, String)>,
  given: Result<Query<NoteQuery>, QueryRejection>,
) -> Answer<Response> {
  let reach = reach(&app, &headers, query(given)?.owner, &note)?;
  blob_answer(&app, &reach.owner, &note, &id)
}

/// One stored image as the image routes answer it, the note's own and the share read alike.
pub(crate) fn blob_answer(app: &App, owner: &str, note: &str, id: &str) -> Answer<Response> {
  let (mime, bytes) = app
    .store
    .blob(owner, note, id)
    .map_err(ApiError::failed)?
    .ok_or_else(|| ApiError::not_found(format!("No image {id} stands with note {note}.")))?;
  Ok(
    (
      StatusCode::OK,
      [(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, KEPT_FOR_GOOD.to_owned())],
      bytes,
    )
      .into_response(),
  )
}

pub(crate) fn json_answer(status: StatusCode, value: impl serde::Serialize) -> Response {
  (status, Json(value)).into_response()
}

// ---------------------------------------------------------------------------------------------------------
// The events the note service publishes

fn sent(event: &StreamEvent) -> Option<Sent> {
  match serde_json::to_string(event) {
    Ok(data) => Some(Sent::default().event(event.kind.clone()).id(event.id.to_string()).data(data)),
    Err(why) => {
      eprintln!("bmo-note: event {} ({}) could not be written to a stream: {why}", event.id, event.kind);
      None
    }
  }
}

fn resume_point(headers: &HeaderMap) -> Answer<Option<i64>> {
  let Some(given) = headers.get("last-event-id").filter(|value| !value.as_bytes().trim_ascii().is_empty())
  else {
    return Ok(None);
  };
  given
    .to_str()
    .ok()
    .and_then(|text| text.trim().parse::<i64>().ok())
    .map(Some)
    .ok_or_else(|| ApiError::bad_request("Last-Event-ID is the number of the last event read."))
}

fn visible(caller: &Caller, service: bool, record: &Record) -> bool {
  service || record.reaches(&caller.owner)
}

async fn events(
  State(app): State<Arc<App>>,
  headers: HeaderMap,
  given: Result<Query<EventsQuery>, QueryRejection>,
) -> Answer<Response> {
  let given = query(given)?;
  let caller = stream_caller(&app, &headers).await?;
  let service = caller.service;
  let resumed = resume_point(&headers)?;
  let after = resumed.or(given.after);
  let kinds: Option<Vec<String>> = given
    .kinds
    .as_deref()
    .map(|kinds| kinds.split(',').map(str::trim).map(str::to_owned).collect());
  let keep = move |record: &Record| {
    let kind_wanted = kinds.as_ref().is_none_or(|kinds| kinds.contains(&record.event.kind));
    kind_wanted && visible(&caller, service, record)
  };
  let paged = header_text(&headers, "accept").is_some_and(|accepted| accepted.contains("application/json"));
  if paged {
    let limit = limit_of(given.limit)?;
    let (records, gone) = app.events.after(after.unwrap_or(app.events.first()));
    if gone && after.is_some() {
      return Err(ApiError::gone("The events after that number are no longer kept; read the notes again."));
    }
    let records: Vec<_> = records.into_iter().filter(|record| keep(record)).collect();
    let more = records.len() > limit as usize;
    let items = records.into_iter().take(limit as usize).map(|record| record.event).collect();
    return Ok(Json(Page::<StreamEvent> { items, more }).into_response());
  }
  let live = app.events.subscribe();
  let backlog = match after {
    Some(after) => {
      let (records, gone) = app.events.after(after);
      if gone {
        return Err(ApiError::gone(
          "The events after that number are no longer kept; read the notes again.",
        ));
      }
      records
    }
    None => Vec::new(),
  };
  let cursor = backlog
    .last()
    .map(|record| record.event.id)
    .or(after)
    .unwrap_or_else(|| app.events.latest());
  let backlog = stream::iter(backlog);
  let live = stream::unfold((live, cursor), |(mut live, cursor)| async move {
    loop {
      match live.recv().await {
        Ok(record) if record.event.id > cursor => {
          let id = record.event.id;
          return Some((record, (live, id)));
        }
        Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
        Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
      }
    }
  });
  let stream = backlog
    .chain(live)
    .filter(move |record| std::future::ready(keep(record)))
    .filter_map(|record| std::future::ready(sent(&record.event).map(Ok::<_, Infallible>)))
    .take_until(app.events.stopped());
  Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(KEEP_OPEN)).into_response())
}
