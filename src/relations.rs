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
  /// Whether `system:root` holds `viewer` on the event stream; an account service that does not answer, or answers
  /// no, holds nothing.
  async fn root_views(&self) -> bool {
    let response = self
      .http
      .post(format!("{}/relations/check", self.address))
      .bearer_auth(&self.token)
      .json(&Relation {
        subject: ROOT,
        relation: "viewer",
        object: STREAM,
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

  /// Writes `system:root` as owner of the event stream; writing what stands changes nothing.
  async fn write_root_owner(&self) -> bool {
    self
      .http
      .put(format!("{}/relations", self.address))
      .bearer_auth(&self.token)
      .json(&Relation {
        subject: ROOT,
        relation: "owner",
        object: STREAM,
      })
      .send()
      .await
      .is_ok_and(|response| response.status().is_success())
  }
}

/// Whether the account service says the console's own read may take every event.
pub(crate) async fn root_views_stream(app: &App) -> bool {
  match Directory::of(app) {
    Ok(accounts) => accounts.root_views().await,
    Err(_) => false,
  }
}

/// Writes the stream's owner tuple until the account service takes it; where no account service is named there is
/// nothing to write.
pub async fn keep_stream_owner(app: Arc<App>) {
  let Ok(accounts) = Directory::of(&app) else {
    return;
  };
  while !accounts.write_root_owner().await {
    tokio::time::sleep(RETRY).await;
  }
}
