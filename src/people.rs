//! The people a reader may share a note with (`docs/api.md`, 「People」): the account service's people directory,
//! searched for the reader, so a caller with no directory of its own finds the account key a share names.

use std::sync::Arc;

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Json;
use axum::routing::get;
use serde_json::Value;

use crate::api::{Answer, caller, query};
use crate::app::App;
use crate::declared;
use crate::error::ApiError;
use crate::peers;
use crate::wire::{Page, PeopleQuery, Person};

/// The most characters a search's words hold.
const WORDS_MAX: usize = 200;
/// The most people one search answers, and how many where none is asked for.
const LIMIT_MAX: i64 = 50;
const LIMIT_DEFAULT: i64 = 20;

pub fn routes() -> Router<Arc<App>> {
  Router::new().route("/people", get(people))
}

async fn people(
  State(app): State<Arc<App>>,
  headers: HeaderMap,
  given: Result<Query<PeopleQuery>, QueryRejection>,
) -> Answer<Json<Page<Person>>> {
  let given = query(given)?;
  let reader = caller(&app, &headers, None)?.owner;
  let words = given.q.as_deref().map(str::trim).unwrap_or_default();
  if words.is_empty() || words.chars().count() > WORDS_MAX {
    return Err(ApiError::bad_request(format!("q is 1 to {WORDS_MAX} characters.")));
  }
  let limit = given.limit.unwrap_or(LIMIT_DEFAULT);
  if !(1..=LIMIT_MAX).contains(&limit) {
    return Err(ApiError::bad_request(format!("limit is 1 to {LIMIT_MAX}.")));
  }
  let answer = Directory::of(&app)?.search(&reader, words, limit).await?;
  let items = answer
    .get("people")
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .map(|person| Person {
      user: text(person, "user"),
      name: text(person, "name"),
      unit: text(person, "organization"),
      title: text(person, "jobTitle"),
    })
    .filter(|person| !person.user.is_empty())
    .collect();
  Ok(Json(Page { items, more: false }))
}

fn text(value: &Value, key: &str) -> String {
  value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// The account service the settings name.
pub(crate) struct Directory {
  pub(crate) http: reqwest::Client,
  pub(crate) address: String,
  pub(crate) token: String,
  /// The note's own key, sent as `Caller-Key`.
  key: Option<String>,
}

impl Directory {
  pub(crate) fn of(app: &App) -> Answer<Self> {
    let settings = &app.settings.accounts;
    let address = settings.address.trim().trim_end_matches('/').to_owned();
    if address.is_empty() {
      return Err(ApiError::no_directory());
    }
    let http = bmo_app_transport::apply(reqwest::Client::builder().no_proxy(), &address)
      .build()
      .map_err(|why| ApiError::failed(why.to_string()))?;
    Ok(Self {
      http,
      address,
      token: settings.token.clone(),
      key: declared::own_key(&app.settings).ok(),
    })
  }

  /// `request` under the server token and the note's key beside it, and without the key where the account service
  /// refuses it, as a release that does not know the key does.
  pub(crate) async fn send(&self, request: reqwest::RequestBuilder) -> reqwest::Result<reqwest::Response> {
    let old = request.bearer_auth(&self.token);
    let keyed = self
      .key
      .as_ref()
      .and_then(|key| old.try_clone().map(|request| request.header("Caller-Key", key)));

    peers::under_key("the account service", keyed, old).await
  }

  /// The directory's search for `reader`, who the account service judges by their own key: it answers the
  /// people of the reader's company alone.
  async fn search(&self, reader: &str, words: &str, limit: i64) -> Answer<Value> {
    let request = self
      .http
      .get(format!("{}/users/search", self.address))
      .query(&[("q", words), ("limit", &limit.to_string())])
      .header("Owner-Key", reader)
      .header("Owner-Role", "member");
    let response = self.send(request).await.map_err(|why| {
      ApiError::directory_failed(format!("The account service could not be reached: {why}"))
    })?;
    let status = response.status();
    if !status.is_success() {
      return Err(ApiError::directory_failed(format!("The account service answered {status}.")));
    }
    response.json().await.map_err(|why| {
      ApiError::directory_failed(format!("The account service's answer does not read: {why}"))
    })
  }
}
