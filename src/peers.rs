//! The note's calls of other units under a unit's key first (`docs/api.md`, 「Calls the note service makes」): a
//! callee that refuses the key is asked the same once more the way it was asked before.

use std::collections::BTreeSet;
use std::sync::Mutex;

use reqwest::{RequestBuilder, Response, StatusCode};

/// `keyed` sent where there is one, and `old` where there is none or `peer` refuses the key.
pub async fn under_key(
  peer: &'static str,
  keyed: Option<RequestBuilder>,
  old: RequestBuilder,
) -> reqwest::Result<Response> {
  if let Some(keyed) = keyed {
    let answer = keyed.send().await?;

    if !matches!(answer.status(), StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
      return Ok(answer);
    }
    said_retry(peer);
  }

  old.send().await
}

/// Says once for each callee that it refused a unit's key.
fn said_retry(peer: &'static str) {
  static SAID: Mutex<BTreeSet<&str>> = Mutex::new(BTreeSet::new());

  if SAID.lock().is_ok_and(|mut said| said.insert(peer)) {
    eprintln!("bmo-note: {peer} refused the unit's key; asked under the token");
  }
}
