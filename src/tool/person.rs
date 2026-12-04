//! Whose account a call of the hosted tool acts for (`docs/api.md`, 「The hosted tool」). One road, taken before
//! any entry reaches a note: the session record's holder, never an argument, asked of the receiver, which answers
//! the holder's own owner account and whether every word of the turn it is answering is that person's own.
//! Nothing of a person is reached on a turn that is not their own, and a supervisor with no account of its own
//! never falls back to the deployment's owner or administrator.

use super::receiver::{Receiver, ReceiverError};
use crate::settings::Settings;

/// The person one call acts for, as the receiver stated them: their account key, never another's.
pub struct Person {
  pub account: String,
}

/// The person the session's holder `supervisor` acts for, refused with the English sentence the caller reads
/// before anything of a note is reached.
pub async fn decide(settings: &Settings, supervisor: &str) -> Result<Person, String> {
  if supervisor.trim().is_empty() {
    return Err("the session names no one holding it, so the call has no person to act for".to_owned());
  }
  let asked = |why: ReceiverError| format!("the receiver could not be asked: {why}");
  let receiver = Receiver::of(settings).map_err(asked)?;
  let acting = receiver.acting_for(supervisor).await.map_err(|why| match why {
    ReceiverError::Refused { .. } => {
      format!("{supervisor} has no account of its own to act as, so no note is reached for it: {why}")
    }
    other => asked(other),
  })?;
  match acting.personal_turn {
    Some(true) => Ok(Person {
      account: acting.account,
    }),
    Some(false) => Err(format!(
      "{supervisor} is answering a turn whose words are not all its own person's: a note entry reads and \
       writes only for the person whose own words the turn answers"
    )),
    None => Err(format!(
      "the receiver said nothing of whose words {supervisor} is answering, so the turn cannot be judged: a \
       note entry reads and writes only where every word of the turn is its own person's"
    )),
  }
}
