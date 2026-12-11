//! The relation that lets the console read the event stream for nobody signed in (`docs/api.md`, 「Events the
//! note service publishes」): the account service holds whether `system:root` views `note/stream:events`, and this
//! service writes the owner tuple that says so when it starts.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::people::Directory;

/// The event stream as an object of the account service's relations.
const STREAM: &str = "note/stream:events";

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

impl Directory {
  /// Whether `subject` holds `relation` on `object`; an account service that does not answer, or answers no,
  /// holds nothing.
  async fn holds(&self, subject: &str, relation: &str, object: &str) -> bool {
    let response = self
      .http
      .post(format!("{}/relations/check", self.address))
      .bearer_auth(&self.token)
      .json(&Relation {
        subject,
        relation,
        object,
      })
      .send()
      .await;
    match response {
      Ok(response) if response.status().is_success() => {
        response.json::<Allowed>().await.is_ok_and(|answer| answer.allowed)
      }
      _ => false,
    }
  }

  /// Writes `subject` as holding `relation` on `object`; writing what stands changes nothing. False where the
  /// account service does not take it, which includes a subject it holds no name for.
  async fn write(&self, subject: &str, relation: &str, object: &str) -> bool {
    self
      .http
      .put(format!("{}/relations", self.address))
      .bearer_auth(&self.token)
      .json(&Relation {
        subject,
        relation,
        object,
      })
      .send()
      .await
      .is_ok_and(|response| response.status().is_success())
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
  accounts.write(&subject, "owner", &object).await && accounts.holds(&subject, "owner", &object).await
}

/// Writes the stream's owner tuple until the account service takes it; where no account service is named there is
/// nothing to write.
pub async fn keep_stream_owner(app: Arc<App>) {
  let Ok(accounts) = Directory::of(&app) else {
    return;
  };
  while !accounts.write(ROOT, "owner", STREAM).await {
    tokio::time::sleep(RETRY).await;
  }
}
