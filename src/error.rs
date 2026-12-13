//! A refusal or a failure, answered in the platform's error shape (`docs/api.md`, 「Codes」).

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use bmo_app_service::{Refusal, Refused};

/// Every code the service answers, each with its status and what it means.
pub const CODES: [(&str, u16, &str); 22] = [
  ("bad-request", 400, "the body or the query is not the shape the route takes"),
  ("unauthorized", 401, "the bearer is missing or wrong"),
  ("forbidden", 403, "the bearer is let in but the caller may not do this"),
  ("no-route", 404, "no route answers this method and path"),
  ("not-found", 404, "nothing stands at the key the path names"),
  ("gone", 410, "a resume from before the events the service keeps"),
  ("too-large", 413, "a document past the stored byte cap"),
  (
    "version-conflict",
    409,
    "a save made from behind the stored version, or a change of blocks from another",
  ),
  ("no-owner", 422, "a service-token call naming no account, neither a reader nor an owner"),
  ("bad-doc", 422, "a doc that is not a TipTap document"),
  ("trashed", 422, "a write on a note standing in the trash"),
  ("not-trashed", 422, "a purge of a note that does not stand in the trash"),
  ("no-folder", 422, "a folder named that is not one of the caller's"),
  ("folder-cycle", 422, "a folder moved under itself or under a folder it holds"),
  ("too-deep", 422, "a folder that would stand past the last level"),
  ("no-block", 422, "a change naming a block the note does not hold"),
  ("unanswered", 502, "the note assistant's ask came back with no answer"),
  ("directory-failed", 502, "the account service's people directory could not answer"),
  ("no-agent", 503, "no agency is named for the note assistant"),
  ("no-directory", 503, "no account service is named for the people directory"),
  (
    "access-unchecked",
    503,
    "the account service did not answer what a call or a link may reach",
  ),
  ("failed", 500, "the service failed"),
];

/// A refusal or a failure: its status, code and sentence, and for a refusal of what the caller may not do, who
/// may do it and the step the caller takes instead (`docs/api.md`, 「Codes」).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiError {
  pub status: u16,
  pub code: String,
  pub error: String,
  pub who_may: Option<String>,
  pub next: Option<String>,
}

impl ApiError {
  fn of(code: &'static str, error: impl Into<String>) -> Self {
    let status = CODES
      .iter()
      .find(|(name, ..)| *name == code)
      .map(|(_, status, _)| *status)
      .unwrap_or(500);

    Self {
      status,
      code: code.to_owned(),
      error: error.into(),
      who_may: None,
      next: None,
    }
  }

  /// Who may do what was refused.
  pub fn who_may(mut self, who: impl Into<String>) -> Self {
    self.who_may = Some(who.into());
    self
  }

  /// The step the caller takes instead.
  pub fn next(mut self, next: impl Into<String>) -> Self {
    self.next = Some(next.into());
    self
  }

  pub fn bad_request(error: impl Into<String>) -> Self {
    Self::of("bad-request", error)
  }

  pub fn unauthorized() -> Self {
    Self::of("unauthorized", "The bearer token is missing or wrong.")
  }

  pub fn forbidden(error: impl Into<String>) -> Self {
    Self::of("forbidden", error)
  }

  pub fn no_route() -> Self {
    Self::of("no-route", "No route answers this method and path.")
  }

  pub fn not_found(error: impl Into<String>) -> Self {
    Self::of("not-found", error)
  }

  pub fn gone(error: impl Into<String>) -> Self {
    Self::of("gone", error)
  }

  pub fn too_large(max: usize) -> Self {
    Self::of("too-large", format!("The body is over the {max} bytes the store keeps."))
  }

  pub fn version_conflict(error: impl Into<String>) -> Self {
    Self::of("version-conflict", error)
  }

  pub fn no_owner() -> Self {
    Self::of("no-owner", "The call names no account to answer for.")
  }

  pub fn bad_doc(error: impl Into<String>) -> Self {
    Self::of("bad-doc", error)
  }

  pub fn trashed(id: &str) -> Self {
    Self::of("trashed", format!("The note {id} stands in the trash."))
  }

  pub fn no_folder(id: &str) -> Self {
    Self::of("no-folder", format!("No folder {id} of the caller's stands."))
  }

  pub fn folder_cycle(id: &str) -> Self {
    Self::of("folder-cycle", format!("Folder {id} cannot stand under itself or a folder it holds."))
  }

  pub fn too_deep() -> Self {
    Self::of("too-deep", "Folders stand at most eight levels deep.")
  }

  pub fn not_trashed(id: &str) -> Self {
    Self::of("not-trashed", format!("The note {id} does not stand in the trash."))
  }

  pub fn no_block(id: &str) -> Self {
    Self::of("no-block", format!("No block {id} stands in the note."))
  }

  pub fn directory_failed(error: impl Into<String>) -> Self {
    Self::of("directory-failed", error)
  }

  pub fn no_directory() -> Self {
    Self::of("no-directory", "No account service is named, so no people directory answers.")
  }

  pub fn access_unchecked(error: impl Into<String>) -> Self {
    Self::of("access-unchecked", error)
  }

  pub fn unanswered(error: impl Into<String>) -> Self {
    Self::of("unanswered", error)
  }

  pub fn no_agent(error: impl Into<String>) -> Self {
    Self::of("no-agent", error)
  }

  pub fn failed(error: impl Into<String>) -> Self {
    Self::of("failed", error)
  }
}

impl From<Refused> for ApiError {
  fn from(refused: Refused) -> Self {
    let Refusal {
      code,
      error,
      who_may,
      next,
    } = refused.refusal;

    Self {
      status: refused.status.as_u16(),
      code,
      error,
      who_may,
      next,
    }
  }
}

impl IntoResponse for ApiError {
  fn into_response(self) -> Response {
    let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let refusal = Refusal {
      code: self.code,
      error: self.error,
      who_may: self.who_may,
      next: self.next,
    };
    bmo_app_service::refusal(status, refusal)
  }
}
