//! A call under a unit's own key (`docs/api.md`, 「Who calls」), judged before any route: the account service answers
//! what the unit holds, and where the call names a person also whether it acts for them and they hold it. A key
//! naming no person passes only where its unit holds the route's object itself, and is never the platform.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::Method;
use axum::http::request::Parts;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use bmo_console_face::OWNER_KEY_HEADER;

use crate::api::{Answer, Credential, credential, header_text};
use crate::app::App;
use crate::error::ApiError;
use crate::people::Directory;
use crate::relations::STREAM;

pub const VIEWER: &str = "viewer";
pub const EDITOR: &str = "editor";

/// The routes of the screens and the tool.
pub const SCREENS: &str = "note/screen:*";
/// The three reads of a project's source.
pub const SOURCES: &str = "note/source:*";
/// The three reads of a linked note, judged on the key alone.
pub const LINK_READS: &str = "note/link-read:root";
/// The reads a share link's holder makes.
pub const LINKS: &str = "note/link:*";
/// The removal of an account or a unit.
pub const REMOVAL: &str = "note/removal:*";
/// The health route.
pub const HEALTH: &str = "note/health:root";
/// The console's own standing: the key holding it is the console's, whose routes the face guards.
pub const CONSOLE: &str = "note/console:root";

/// Lets a call under a unit's key on to its route where the unit holds what the route asks; a call under a token,
/// and one with no bearer at all, is the route's own to judge.
pub async fn admit(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
  let (parts, body) = request.into_parts();
  if let Ok(Credential::Key(key)) = credential(&app, &parts.headers)
    && let Err(refused) = judged(&app, &key, &parts).await
  {
    return refused.into_response();
  }

  next.run(Request::from_parts(parts, body)).await
}

async fn judged(app: &App, key: &str, request: &Parts) -> Answer<()> {
  let path = request.uri.path();
  let changing = if matches!(request.method, Method::GET | Method::HEAD) { VIEWER } else { EDITOR };
  let named = || header_text(&request.headers, OWNER_KEY_HEADER).map(account).transpose();
  let needed = || named()?.ok_or_else(|| refused("a route of a person with no person named in Owner-Key"));
  let (relation, object, person) = if path == "/health" {
    (VIEWER, HEALTH, None)
  } else if path == "/events" {
    match named()? {
      Some(person) => (VIEWER, SCREENS, Some(person)),
      None => (VIEWER, STREAM, None),
    }
  } else if path.starts_with("/shares/") {
    (VIEWER, LINKS, None)
  } else if path.starts_with("/accounts/") || path.starts_with("/org-units/") {
    (changing, REMOVAL, named()?)
  } else if path.starts_with("/links/") {
    needed()?;
    (VIEWER, LINK_READS, None)
  } else if path.starts_with("/project-source/") {
    (VIEWER, SOURCES, Some(needed()?))
  } else {
    (changing, SCREENS, Some(needed()?))
  };

  if holds(app, key, relation, object, person).await? {
    Ok(())
  } else {
    Err(refused(&format!("{relation} on {object}")))
  }
}

/// Whether the key's unit is the console, the one unit whose word on a person's role is read.
pub(crate) async fn is_console(app: &App, key: &str) -> bool {
  holds(app, key, EDITOR, CONSOLE, None).await.unwrap_or(false)
}

/// Whether the unit behind `key` holds `relation` on `object`; where a person is named, the unit holds it of its
/// own, acts for them, and they hold it. A service that does not answer is the request's fault, and never a yes.
async fn holds(app: &App, key: &str, relation: &str, object: &str, person: Option<&str>) -> Answer<bool> {
  let accounts = Directory::of(app).map_err(|why| ApiError::access_unchecked(why.error))?;
  let held = match person {
    None => accounts.caller_holds(key, relation, object, None).await,
    // The person's own check never reads the unit's line, so the unit's is asked beside it.
    Some(person) => {
      let person = format!("user:{person}");
      let (own, theirs) = tokio::join!(
        accounts.caller_holds(key, relation, object, None),
        accounts.caller_holds(key, relation, object, Some(&person))
      );

      own.and_then(|own| Ok(theirs? && own))
    }
  };

  held.map_err(|why| {
    ApiError::access_unchecked(format!("The account service did not answer a caller check: {why}"))
  })
}

/// The account id an owner key names; a key that is none names no person a unit acts for.
fn account(owner: &str) -> Answer<&str> {
  let id = owner.bytes().all(|byte| byte.is_ascii_digit()) && owner.parse::<i64>().is_ok_and(|id| id > 0);

  if id { Ok(owner) } else { Err(refused("an owner key that is no account's id")) }
}

fn refused(what: &str) -> ApiError {
  ApiError::forbidden(format!("The call's key does not hold {what}."))
    .who_may("a unit whose design gives its key the relation, for a person it acts for")
    .next("Call with a key the account service holds the relation for.")
}
