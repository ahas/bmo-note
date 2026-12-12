//! The relation that lets the console read the event stream for nobody signed in (`docs/api.md`, 「Events the
//! note service publishes」): the account service holds whether `system:root` views `note/stream:events`, and this
//! service writes the owner tuple that says so when it starts.

use std::sync::Arc;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::app::App;
use crate::people::Directory;

/// The event stream as an object of the account service's relations.
pub(crate) const STREAM: &str = "note/stream:events";

/// The platform's own subject, which stands for a read that names no person.
const ROOT: &str = "system:root";

/// How long a write the account service did not take waits before it is made again.
const RETRY: Duration = Duration::from_secs(2);

#[derive(Serialize)]
struct Relation<'a> {
  subject: &'a str,
  relation: &'a str,
  object: &'a str,
}

#[derive(Deserialize)]
struct Allowed {
  allowed: bool,
}

#[derive(Deserialize)]
struct Verdict {
  holds: bool,
}

impl Directory {
  /// Whether `subject` holds `relation` on `object`, as the account service answers, or why it gave no answer.
  pub(crate) async fn asked(&self, subject: &str, relation: &str, object: &str) -> Result<bool, String> {
    let request = self.http.post(format!("{}/relations/check", self.address)).json(&Relation {
      subject,
      relation,
      object,
    });
    let answer: Allowed = self.answer(request).await?;

    Ok(answer.allowed)
  }

  /// Whether `subject` holds `relation` on `object`; an account service that does not answer, or answers no,
  /// holds nothing.
  async fn holds(&self, subject: &str, relation: &str, object: &str) -> bool {
    self.asked(subject, relation, object).await.unwrap_or(false)
  }

  /// Whether the unit `key` belongs to holds `relation` on `object`, and for `acting_for`, a person `user:<id>`,
  /// whether it acts for them and they hold it: `POST /callers/check`. A key it does not know holds nothing.
  pub(crate) async fn caller_holds(
    &self,
    key: &str,
    relation: &str,
    object: &str,
    acting_for: Option<&str>,
  ) -> Result<bool, String> {
    let mut body = json!({ "key": key, "relation": relation, "object": object });
    if let Some(person) = acting_for {
      body["for"] = json!(person);
    }
    let request = self.http.post(format!("{}/callers/check", self.address)).json(&body);
    let verdict: Verdict = self.answer(request).await?;

    Ok(verdict.holds)
  }

  async fn answer<T: DeserializeOwned>(&self, request: reqwest::RequestBuilder) -> Result<T, String> {
    let response = self.send(request).await.map_err(|why| why.to_string())?;
    let status = response.status();
    if !status.is_success() {
      return Err(format!("it answered {status}"));
    }

    response.json().await.map_err(|why| why.to_string())
  }

  /// Writes `subject` as holding `relation` on `object`, until `ends` in epoch milliseconds where it is given;
  /// writing what stands changes nothing. False where the account service does not take it, which includes a
  /// subject it holds no name for.
  pub(crate) async fn write(&self, subject: &str, relation: &str, object: &str, ends: Option<i64>) -> bool {
    let mut body = json!({ "subject": subject, "relation": relation, "object": object });
    if let Some(ends) = ends {
      body["expiresAt"] = json!(ends);
    }
    let request = self.http.put(format!("{}/relations", self.address)).json(&body);

    self.send(request).await.is_ok_and(|response| response.status().is_success())
  }

  /// Takes the relation off; false where the account service does not take that.
  pub(crate) async fn remove(&self, subject: &str, relation: &str, object: &str) -> bool {
    let request = self.http.delete(format!("{}/relations", self.address)).json(&Relation {
      subject,
      relation,
      object,
    });

    self.send(request).await.is_ok_and(|response| response.status().is_success())
  }
}

/// Whether `system:root` holds `viewer` on the event stream, as the account service answers.
async fn root_views(accounts: &Directory) -> bool {
  accounts.holds(ROOT, "viewer", STREAM).await
}

/// Whether the account service says the console's own read may take every event.
pub(crate) async fn root_views_stream(app: &App) -> bool {
  match Directory::of(app) {
    Ok(accounts) => root_views(&accounts).await,
    Err(_) => false,
  }
}

/// Whether the account service says the person the key names owns their own account realm,
/// `note/account:<key>`, a relation written first as every read of the realm does. A key that is no account id,
/// a person the account service holds no name for, and an account service that does not answer or is not named
/// hold none.
pub(crate) async fn owns_own_account(app: &App, key: &str) -> bool {
  if key.is_empty() || !key.bytes().all(|byte| byte.is_ascii_digit()) {
    return false;
  }
  let Ok(accounts) = Directory::of(app) else {
    return false;
  };
  let subject = format!("user:{key}");
  let object = format!("note/account:{key}");
  accounts.write(&subject, "owner", &object, None).await && accounts.holds(&subject, "owner", &object).await
}

/// Writes the stream's owner tuple until the account service takes it; where no account service is named there is
/// nothing to write.
pub async fn keep_stream_owner(app: Arc<App>) {
  let Ok(accounts) = Directory::of(&app) else {
    return;
  };
  while !accounts.write(ROOT, "owner", STREAM, None).await {
    tokio::time::sleep(RETRY).await;
  }
}
