//! The events the note service publishes (`docs/api.md`, 「Events the note service publishes」): kept
//! since the start, at most the last 1000, numbered upward from the start's moment in milliseconds
//! times 1000, and handed to every open stream as they are published.

use std::ops::Deref;

use bmo_app_events as shared;
use serde::Serialize;

/// One event, and the accounts it reaches: a console reader is given an event it stands among alone.
pub type Record = shared::Record<Vec<String>>;

/// The kept events and the live readers.
#[derive(Default)]
pub struct Events(shared::Events<Vec<String>>);

impl Deref for Events {
  type Target = shared::Events<Vec<String>>;

  fn deref(&self) -> &Self::Target {
    &self.0
  }
}

impl Events {
  pub fn new() -> Self {
    Self::default()
  }

  /// One event published to the accounts of `audience`.
  pub fn publish(&self, kind: &str, data: impl Serialize, audience: Vec<String>) {
    self.0.publish(kind, serde_json::to_value(data).unwrap_or_default(), audience);
  }
}
