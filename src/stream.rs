//! The event stream (`docs/api.md`, 「Events the note service publishes」): who reads it, as a page or as it
//! comes. It judges its own caller, so it stands outside the console face's guard on the screens' routes.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::sse::{Event as Sent, KeepAlive, Sse};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::get;
use bmo_console_face::OWNER_KEY_HEADER;
use futures_util::{StreamExt, stream};

use crate::api::{Answer, Caller, Credential, caller, credential, header_text, limit_of, query};
use crate::app::App;
use crate::error::ApiError;
use crate::events::Record;
use crate::relations;
use crate::wire::{EventsQuery, Page, StreamEvent};

/// How often a comment line keeps a stream open.
const KEEP_OPEN: StdDuration = StdDuration::from_secs(15);

pub fn routes() -> Router<Arc<App>> {
  Router::new().route("/events", get(events))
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
