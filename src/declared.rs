//! What the unit's own design allows, declared to the account service (`relations.toml`, `docs/api.md`,
//! 「Who calls」): the unit calls under its own key once it starts, and the whole list replaces what it declared
//! before.

use std::sync::Arc;
use std::time::Duration;

use bmo_app_service::{Chain, Designed, identity_key, read_designed};

use crate::settings::Settings;

/// The namespace the unit's objects and its key stand under.
pub const NAMESPACE: &str = "note";

/// The unit's relations, as the file at the repository's root states them.
pub const RELATIONS: &str = include_str!("../relations.toml");

/// How long the account service has to answer one declaration.
const WAIT: Duration = Duration::from_secs(30);

/// The lines of the unit's own `relations.toml`.
pub fn lines() -> Result<Vec<Designed>, String> {
  read_designed(RELATIONS)
}

/// The unit's own key, where the settings' data root holds one.
pub fn own_key(settings: &Settings) -> Result<String, String> {
  unit_key(settings, NAMESPACE)
}

/// The key of the unit of `namespace`, where the settings' data root holds one.
pub fn unit_key(settings: &Settings, namespace: &str) -> Result<String, String> {
  identity_key(&settings.data_root(), namespace)
}

/// The relations declared as soon as the account service answers, asked again after `pause` while it does not.
/// Where the settings name no account service nothing is asked; a missing key or a refusal is the error.
pub async fn declare(settings: &Settings, pause: Duration) -> Result<(), String> {
  let accounts = &settings.accounts;
  let address = accounts.address.trim();
  if address.is_empty() {
    return Ok(());
  }

  let key = own_key(settings)?;
  let chain = Chain::new(address, &accounts.token, NAMESPACE, WAIT).with_road(bmo_app_transport::apply);

  chain.declare_when_answered(&key, &lines()?, pause).await.map_err(|why| why.to_string())
}

/// The declaration made beside the serving: a failure is said once in the journal and the unit serves all the same.
pub async fn keep_declared(settings: Arc<Settings>, pause: Duration) {
  if let Err(why) = declare(&settings, pause).await {
    eprintln!("bmo-note: the relations were not declared: {why}");
  }
}
