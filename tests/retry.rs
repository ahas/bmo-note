//! The note's calls of the account service under its own key (`docs/api.md`, 「Calls the note service makes」):
//! the key rides beside the server token, and a call refused with it is made once more without it, as an account
//! service of a release that does not know the key answers.

use axum::http::StatusCode;

use crate::standin::{KEY_OWN, keyed_settings, stand_designed};
use crate::support::{Ran, Scratch, answered, held_port};

#[tokio::test]
async fn a_call_the_account_service_refuses_with_the_key_is_made_once_more_without_it() {
  let (address, accounts) = stand_designed().await;
  let scratch = Scratch::make("retry-accounts");
  let (listener, listen) = held_port().await;
  let ran = Ran::start(keyed_settings(&scratch, listen, &address), listener).await;
  let searched = || {
    let seen = &accounts.lock().unwrap().seen;
    let keys = seen.iter().filter(|(line, _)| line == "GET /users/search").map(|(_, key)| key.clone());
    keys.collect::<Vec<_>>()
  };
  let search = || ran.as_reader("GET", "/people?q=test", "7", "member");

  let (status, answer) = answered(search()).await;
  assert_eq!(status, StatusCode::OK, "{answer}");
  assert_eq!(searched(), [Some(KEY_OWN.to_owned())]);

  accounts.lock().unwrap().refuses_keys = true;

  let (status, answer) = answered(search()).await;
  assert_eq!(status, StatusCode::OK, "{answer}");
  assert_eq!(searched()[1..], [Some(KEY_OWN.to_owned()), None]);
}
